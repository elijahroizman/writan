// A Word document open in the engine: the WebAssembly document, the state the toolbar and
// inspector read, and what the page view needs to draw. Commands go in; after each one the
// layout, the selection and the state are brought up to date and subscribers hear about it.

import { focusInPlace } from '../../lib/inPlace'
import { CANT_LOAD } from '../../lib/platform'
import { fontsSettled, preloadFonts, wordHost } from '../host'
import { OfficeEngineBase, openHeldEngine } from '../base'
import { inCurrentFormat } from '../import/client'
import { expectKind, loadEngine, timer } from '../load'
import { loadOnDemand, loadOnDemandToOpen, sendOnDemandIfWanted, startOnDemand, stopWaiting } from '../onDemand'
import { BASE_FONTS } from '../preload'
import { darkHtml } from '../pageColors'
import { giveMathFont, mathFont, sendMathFontIfWanted } from '../../math/mathFont'
import type { AltText } from '../alt'
import { letterPaper } from '../../lib/region'
import type { CommentOp } from '../../editors/docx/sharedComments'
import type { WordDoc } from '../wasm/office_word_wasm'

export interface WordState {
  bold: boolean
  italic: boolean
  underline: boolean
  strike: boolean
  smallCaps: boolean
  superscript: boolean
  subscript: boolean
  font: string | null
  size: number | null
  /** Space between letters, in twentieths of a point. */
  spacing: number | null
  color: string | null
  highlight: string | null
  style: string | null
  /** The text's own style, over its paragraph's. */
  textStyle: string | null
  /** Goes up whenever the styles change. */
  stylesVersion: number
  align: 'left' | 'center' | 'right' | 'justify' | null
  /** The paragraph runs right to left. */
  rtl: boolean
  list: 'bullet' | 'numbered' | null
  lineSpacing: number | null
  /** The selected paragraphs' indents and spacing in twentieths of a point; null where they differ. */
  indents: ParaIndents
  canUndo: boolean
  canRedo: boolean
  dirty: boolean
  hasSelection: boolean
  table: TableState | null
  image: {
    widthEmu: number
    heightEmu: number
    crop: { left: number; top: number; right: number; bottom: number }
    canCrop: boolean
    canResize: boolean
    rotationDegrees: number
    media: string
  } | null
  /** The alt text of the picture or drawing that's selected, or of the table the caret is in. */
  alt?: AltText
  /** It can be marked decorative. */
  decorates: boolean
  /** A drawing is selected: a text box, a shape, or a picture that floats. */
  drawing: boolean
  /** The text of a box is being edited. */
  textBox: boolean
  headerFooter: 'header' | 'footer' | null
  /** The footnote or endnote being edited, by index. */
  note: number | null
  link: string | null
  linkTag?: string
  mathTag?: string
  /** Edits are recorded as tracked changes (the document's setting). */
  tracking: boolean
  /** Tracked changes have been made here with no name to sign them. */
  unsigned: boolean
  /** Tracked changes show with their marks, not as the text would be with them accepted. */
  markup: boolean
  /** The content control the caret is in. */
  control?: { kind: ControlKind; key: string; locked: boolean }
  /** What the document lets people do with it, if that's not everything. `open`: the text at the caret can be changed. */
  restriction?: { kind: Restriction; password: boolean; open: boolean }
  /** Goes up when an edit isn't made because the document doesn't allow it there. */
  refused: number
  page: { current: number; total: number }
}

export type Restriction = 'readOnly' | 'comments' | 'trackedChanges' | 'forms'

/** `other`: one whose text can be edited, and that isn't one of the kinds here. */
export type ControlKind = 'text' | 'checkBox' | 'dropDown' | 'comboBox' | 'date' | 'picture' | 'other'

/** A content control (`doc.controls`). */
export interface ControlInfo {
  /** What it goes by while the document is open. */
  key: string
  kind: ControlKind
  title: string
  placeholder: string
  /** It shows its placeholder. */
  empty: boolean
  text: string
  checked: boolean
  choices: string[]
  /** `2026-12-28`, or '' for none. */
  date: string
  /** As Word writes one: `d MMMM yyyy`. */
  format: string
  lang: string
  noDelete: boolean
  noEdit: boolean
  /** The paragraph it starts in. */
  path: number[]
}

/** A style to choose from. */
export interface StyleOption {
  styleId: string
  name: string
  /** For text, not paragraphs. */
  character?: boolean
  /** Made by someone, not one of Word's own. */
  custom?: boolean
  basedOn?: string
}

/** How a style looks; null where neither it nor what it's based on says. */
export interface StyleLook {
  font: string | null
  /** Half-points. */
  size: number | null
  bold: boolean | null
  italic: boolean | null
  underline: boolean | null
  strike: boolean | null
  smallCaps: boolean | null
  color: string | null
  spacing: number | null
  align: 'left' | 'center' | 'right' | 'justify' | null
  lineSpacing: number | null
  indents: ParaIndents
}

/** What to make of a style (`saveStyle`, `styleInfo`): a new one, with the selection's look, without an `id`. */
export interface StyleDraft {
  id?: string
  name?: string
  character?: boolean
  /** Take the style `id` out instead: one that someone made. */
  delete?: boolean
  /** What to take over from the selection: nothing, its look, or its look and the selected text too. A new style takes all, one that's there nothing. */
  take?: 'nothing' | 'look' | 'all'
  /** '' for none. */
  basedOn?: string
  /** '' for the same style. */
  next?: string
  look?: Partial<Omit<StyleLook, 'indents'>> & { indents?: Partial<ParaIndents> }
}

export interface StyleInfo {
  name: string
  character: boolean
  custom: boolean
  basedOn: string | null
  next: string | null
  look: StyleLook
}

/** The parts of a table its style can have looks for, that are on or off for each table (`tableLook`). */
export type TablePart = 'firstRow' | 'lastRow' | 'firstColumn' | 'lastColumn' | 'bandedRows' | 'bandedColumns'

export interface TableState {
  rows: number
  columns: number
  /** How wide the selected columns are, in twips, or null when they differ. */
  columnWidth: number | null
  /** Its first row repeats on each page. */
  headerRows: boolean
  /** More than one cell is selected. */
  cells: boolean
  /** Its style's id and name. */
  style: string | null
  styleName: string | null
  look: Record<TablePart, boolean>
}

/** How a part of a table looks in a style, or what to change of it. What's left out, the style doesn't say, or stays. */
export interface TablePartLook {
  /** RRGGBB, or '' for none. */
  fill?: string | null
  /** The sides with a line, `insideH` and `insideV` too, or the sides to change. `none` turns one off, '' leaves it to the whole table. */
  borders?: { side: string; line: string; size: number; color: string }[] | null
  font?: string | null
  /** Half-points. */
  size?: number | null
  bold?: boolean | null
  italic?: boolean | null
  /** RRGGBB, or '' for the text's own. */
  color?: string | null
  align?: 'left' | 'center' | 'right' | 'justify' | null
  /** 0, 1 or 2 from the top. */
  valign?: number | null
}

/** A table style (`tableStyles`). Its parts go by Word's names: `wholeTable`, `firstRow`, `band1Horz`… */
export interface TableStyleInfo {
  id: string
  name: string
  /** Whether the document has it, or it's one of Word's own that isn't in it yet. */
  used: boolean
  parts: Record<string, TablePartLook>
}

/** The list the caret is in (`listLook`). */
export interface ListLook {
  /** The caret's level, from 0. */
  level: number
  /** The number of the caret's paragraph at its level. */
  number: number
  levels: LevelDraft[]
  /** The list style that has these levels: its id and name. */
  style: [id: string, name: string] | null
  /** The document's pictures for bullets: each one's id, and its picture's. */
  pictures: [id: string, media: string][]
}

/** A list style (`listStyles`), with enough of its levels to show what it's like. */
export interface ListStyle {
  id: string
  name: string
  levels: LevelDraft[]
}

/** One of a list's nine levels, or what to change of it (`saveList`). */
export interface LevelDraft {
  /** Word's name for the numbers, like `decimal`; `bullet` or `none`. */
  format?: string
  /** The label, with `%1` for the first level's number, or the bullet. */
  text?: string
  start?: number
  /** Where the number and the text start, in twentieths of a point from the margin. */
  numberAt?: number
  textAt?: number
  /** Which side of the number is there: `left`, `center` or `right`. */
  align?: string
  /** `tab`, `space` or `nothing`. */
  after?: string
  /** The numbers of the levels above are digits here. */
  legal?: boolean
  /** Starts again after a level above. */
  restart?: boolean
  /** The style whose paragraphs are at this level, or '' for none. */
  style?: string
  /** How the number looks. '' and 0 are as the paragraph's text. */
  font?: string
  /** Half-points. */
  size?: number
  bold?: boolean
  italic?: boolean
  /** RRGGBB. */
  color?: string
  /** The picture that's the bullet (`addBulletPicture`), or '' for none. */
  picture?: string
}

/** The words or picture behind the text of every page (`watermark`). */
export interface Watermark {
  text: string
  font: string
  /** In points; null is as big as fits. */
  size: number | null
  /** RRGGBB. */
  color: string
  diagonal: boolean
  /** Half see-through. */
  faded: boolean
  /** What the picture goes by (`addWatermarkPicture`), or null for words. */
  picture: string | null
  /** A percentage of the picture's own size; null is as wide as the text. */
  scale: number | null
  /** Lightened, so the text in front of it can be read. */
  washout: boolean
}

/** What a cross-reference is to: a paragraph, a bookmark, a note, or a paragraph in a text box. Only the engine reads it. */
export type RefTarget = { para: string } | { path: number[] } | { mark: string } | { note: [kind: 'footnote' | 'endnote', id: string] } | { boxed: unknown[] }
/** What it shows of that. */
export type RefShow = 'text' | 'page' | 'number' | 'fullNumber' | 'relativeNumber' | 'note' | 'raisedNote' | 'place'
/** The part of a caption it's to: all of it, its label and number, or its text. */
export type RefPart = 'whole' | 'label' | 'text'

export interface RefItem {
  to: RefTarget
  text: string
  number?: string
  /** Its paragraph in the body, for one that's one. */
  path?: number[]
}

/** How the captions with a label are numbered. */
export interface CaptionNumbers {
  /** Word's name for the numbers, like `decimal`. */
  format: string
  /** The level of heading whose number goes in front. */
  chapter: number | null
  /** What's between the two. */
  between: string
}

/** A source citations are made from. */
export interface Source {
  tag: string
  /** Word's name for what it is, like `Book`. */
  kind: string
  /** What's known of it, by Word's names. */
  fields: Record<string, string>
  /** Who did what: people, by last, first and middle name, or an organization. */
  names: Record<string, [last: string, first: string, middle: string][] | string>
}

/** A source in a citation, and what the citation says of it. */
export interface Cited {
  tag: string
  pages: string
  volume: string
  prefix: string
  suffix: string
  noAuthor: boolean
  noYear: boolean
  noTitle: boolean
}

export interface Cites {
  /** Each with its entry in a bibliography. */
  sources: (Source & { cited: boolean; text: string })[]
  /** Null for one of Word's styles that isn't followed here. */
  style: string | null
  styles: string[]
  /** The citation the caret is at. */
  citation: Cited[] | null
}

/** What there is to refer to, and what the caret is in (`WordEngine.references`). */
export interface References {
  /** Word's own labels and the document's, each with its captions. */
  labels: { label: string; numbers: CaptionNumbers; captions: RefItem[] }[]
  headings: RefItem[]
  numbered: RefItem[]
  bookmarks: RefItem[]
  footnotes: RefItem[]
  endnotes: RefItem[]
  /** What a caption put in now is for; null for the text. Left out where none can go. */
  item?: 'picture' | 'table' | 'equation' | null
  caption: { label: string; bare: boolean; text: string } | null
  reference: { to: RefTarget | null; part: RefPart; show: RefShow; place: boolean; link: boolean; between: string | null } | null
  figures: { label: string; look: { bare: boolean; links: boolean; pages: boolean; right: boolean }; block: number } | null
  cites: Cites
}

/** The selected paragraphs' borders, tab stops and the like (`paraFormat`); null where they differ. To change some, only those. */
export interface ParaFormat {
  keepNext: boolean | null
  keepLines: boolean | null
  pageBreakBefore: boolean | null
  /** The stops all of them have. Changing these leaves the ones only some have. */
  tabs: TabStop[] | null
  /** Whether some have others too. */
  tabsDiffer?: boolean
  /** The sides that have a line. To take one off, its `line` is 'none'. */
  borders: ParaSide[] | null
  /** RRGGBB, or '' for none. */
  shading: string | null
}

export interface TabStop {
  /** Twentieths of a point from the margin. */
  at: number
  kind: string
  leader: string
}

export interface ParaSide {
  side: 'top' | 'bottom' | 'left' | 'right' | 'between'
  line: string
  /** Eighths of a point. */
  size: number
  /** RRGGBB, or 'auto'. */
  color: string
  /** Points from the text. Left out, it stays, or is Word's own. */
  space?: number
}

/** What a command on a style answers. `name`: it can't be called that. */
export type StyleAnswer = { id: string; error?: undefined } | { error: 'name' | 'missing' | 'loading' }

export interface ParaIndents {
  /** From the page's margins to the edges of the text (the first line's, with a hanging indent). */
  left: number | null
  right: number | null
  /** Negative for a hanging indent. */
  firstLine: number | null
  before: number | null
  after: number | null
}

/** A tracked change in the document. */
export interface Revision {
  id: string
  kind: 'insertion' | 'deletion' | 'movedFrom' | 'movedTo' | 'formatting' | 'paragraph' | 'row' | 'column' | 'cells'
  author: string
  date?: string
  text: string
  /** The author's color on the page (`#RRGGBB`). */
  color: string
}

/** (page, x, y, width, height, set, id) */
export type OverlayMark = [number, number, number, number, number, string, string]

const EMPTY_MARKS: OverlayMark[] = []
const NO_REVISIONS: Revision[] = []

class OverlayView implements Overlay {
  caret?: [number, number, number, number]
  caretW?: number
  rects: [number, number, number, number, number][]
  image?: [number, number, number, number, number]
  drawing?: DrawingBox
  editing?: DrawingBox
  turned?: [number, number, number, number, number]
  paragraph?: [number, number, number, number, number][]
  control?: [number, number, number, number, number][]
  private readonly readMarks: () => OverlayMark[] | undefined

  constructor(raw: Omit<Overlay, 'marks'>, readMarks: () => OverlayMark[] | undefined) {
    this.caret = raw.caret
    this.caretW = raw.caretW
    this.rects = raw.rects
    this.image = raw.image
    this.drawing = raw.drawing
    this.editing = raw.editing
    this.turned = raw.turned
    this.paragraph = raw.paragraph
    this.control = raw.control
    this.readMarks = readMarks
  }

  get marks(): OverlayMark[] | undefined {
    return this.readMarks()
  }
}

export interface Overlay {
  caret?: [number, number, number, number]
  /** How wide the caret is in text turned a quarter, where it lies across with no height. */
  caretW?: number
  rects: [number, number, number, number, number][]
  image?: [number, number, number, number, number]
  /** A selected drawing. */
  drawing?: DrawingBox
  /** The box whose text is being edited. */
  editing?: DrawingBox
  /** Where its text is turned: the text's box if it weren't, and by how many degrees it is. The caret and
   * the selection are as if it weren't. */
  turned?: [x: number, y: number, width: number, height: number, rot: number]
  /** (page, x, y, width, height, set, id) */
  marks?: OverlayMark[]
  /** The paragraph holding the caret, one box per page: (page, x, y, width, height). */
  paragraph?: [number, number, number, number, number][]
  /** The content control the caret is in: a box for each of its lines, or one a page for one around paragraphs. */
  control?: [number, number, number, number, number][]
}

/** A drawing's page and box there before it's turned, and by how many degrees it is. `floating`: it can
 * be dragged. `picture`: a corner keeps its proportions. `inside`: it's one of a group's. */
export type DrawingBox = [page: number, x: number, y: number, w: number, h: number, rot: number, kind: { floating: boolean; picture: boolean; inside: boolean }]

const EMPTY_STATE: WordState = {
  bold: false,
  italic: false,
  underline: false,
  strike: false,
  smallCaps: false,
  superscript: false,
  subscript: false,
  font: null,
  size: null,
  spacing: null,
  color: null,
  highlight: null,
  style: null,
  textStyle: null,
  stylesVersion: 0,
  align: null,
  rtl: false,
  list: null,
  lineSpacing: null,
  indents: { left: null, right: null, firstLine: null, before: null, after: null },
  canUndo: false,
  canRedo: false,
  dirty: false,
  hasSelection: false,
  table: null,
  image: null,
  drawing: false,
  decorates: false,
  textBox: false,
  headerFooter: null,
  note: null,
  link: null,
  tracking: false,
  unsigned: false,
  markup: true,
  refused: 0,
  page: { current: 1, total: 1 },
}

/** Gives the module the math font, fetched meanwhile, once `code` has loaded what takes it. */
async function sendMathFont(engine: typeof import('../wasm/office_word_wasm'), code: Promise<void> | null) {
  await Promise.all([engine.hasMathFont() ? null : mathFont(), code])
  if (engine.hasOnDemand()) await giveMathFont(engine)
}

export class WordEngine extends OfficeEngineBase<WordDoc> {
  readonly kind = 'word'
  /** Every page's size, in pixels. */
  sizes: [number, number][] = []
  state: WordState = EMPTY_STATE
  overlay: Overlay = { rects: [] }
  /** Goes up when pages must be drawn again. */
  revision = 0
  /** The page view's text field, which takes the keyboard. */
  input: HTMLElement | null = null
  /** Maps between the screen and page coordinates, set by the page view. */
  pagePoint: ((clientX: number, clientY: number) => { page: number; x: number; y: number }) | null = null
  toClient: ((page: number, x: number, y: number) => { x: number; y: number }) | null = null
  /** Asks the page view to scroll to the caret once the next change is drawn: just into view, or to the top. */
  willReveal: ((where: 'near' | 'top') => void) | null = null
  /** Colors for each set of marks (find's matches, comments), or a wavy underline (spelling). */
  markStyles: Record<string, { color: string; activeColor?: string; activeId?: string; squiggle?: boolean }> = { search: { color: 'rgba(255, 210, 63, 0.55)' } }
  /** The 1-based page most visible in the viewport (updated by the page view on scroll). */
  visiblePage = 1
  /** Goes up when a picture arrives after the pages were drawn (an equation, a converted metafile), so they draw again. */
  mediaVersion = 0
  private visiblePageListeners = new Set<() => void>()
  /** The tracked changes, for the document's `revision` and its `revisionsVersion`. */
  private revisionList: { revision: number; version: number; list: Revision[] } | null = null
  private progressive = false
  private cancelProgressive: (() => void) | null = null
  private lastPaginationVersion = -1
  private marksKey: string | null = null
  private markWindow: { key: string; from: number; to: number; marks: OverlayMark[] } | null = null
  private allMarksCache: { key: string; marks: OverlayMark[] } | null = null
  private readonly readAllMarks = (): OverlayMark[] | undefined => this.allMarks()
  /** Monotonic versions for secondary inspector queries; plain text typing skips redundant bumps. */
  private paraFormatVersion = 0
  private shapeInfoVersion = 0
  private controlInfoVersion = 0
  private pageSetupVersion = 0
  private cachedParaFormat: { version: number; raw: string } | null = null
  private cachedShapeInfo: { version: number; raw: string } | null = null
  private cachedControlSettings: { version: number; raw: string } | null = null
  private cachedPageSetup: { version: number; raw: string; sections: number } | null = null

  /** Lays the document out again once the math font arrives. */
  private readonly mathFontArrived = () => {
    if (this.disposed) return
    this.doc.fontsChanged()
    this.refresh(true)
  }

  /** Lays the document out again once the code for something in it arrives (engine/onDemand.ts). */
  private readonly onDemandArrived = () => {
    if (this.disposed) return
    this.finishProgressive()
    this.doc.fontsChanged()
    this.mediaVersion++
    this.refresh(true)
  }

  protected get drawRevision() {
    return this.revision
  }

  private constructor(
    doc: WordDoc,
    release: () => void,
    private readonly module: typeof import('../wasm/office_word_wasm'),
  ) {
    super(doc, release, 'w', {
      onLateMedia: () => {
        this.mediaVersion++
      },
      onFonts: () => this.refresh(true),
    })
  }

  protected override onBeforeFontRefresh() {
    this.finishProgressive()
  }

  /**
   * Opens a Word file, or a new document for `null`: on US Letter in the Letter countries, else
   * on A4. `progressive`, for the editor only: a large document lays out its first blocks, paints
   * them, and completes shortly after (see finishProgressive). Everyone else (export, version preview, agents) gets the whole layout.
   */
  static open(bytes: Uint8Array | null, { progressive = false } = {}): Promise<WordEngine> {
    return openHeldEngine<WordEngine>('word', async (release, track, trackDoc) => {
      const t = timer()
      expectKind(bytes, 'word')
      if (bytes) bytes = await inCurrentFormat(bytes, 'word')
      // A new document takes the paper of where the computer is, as Word's do.
      const blank = !bytes?.length
      if (bytes) startOnDemand(bytes)
      const [engine, , letter] = await Promise.all([loadEngine('word'), preloadFonts(BASE_FONTS), blank ? letterPaper() : false])
      t('engine+fonts')
      const doc = trackDoc(new engine.WordDoc(bytes ?? new Uint8Array(), wordHost, letter))
      t('read')
      const fonts = (JSON.parse(doc.documentFonts()) as string[]).slice(0, 12).map((f) => `"${f.replace(/"/g, '')}"`)
      // Equations lay out with the math font, so a document with any gets it before its first
      // layout. Without it they show as text, and the next layout asks again. Their code comes
      // first (onDemand.ts).
      const code = doc.needsOnDemand() ? loadOnDemandToOpen('word', engine) : null
      await Promise.all([fonts.length ? preloadFonts(fonts) : null, doc.hasMath() ? sendMathFont(engine, code).catch(() => {}) : null])
      t('doc fonts')
      const e = track(new WordEngine(doc, release, engine))
      // Keep short documents on a single layout pass, but draw a smaller prefix before first paint.
      const progressiveSizes = progressive ? doc.startProgressive(100, 32) : 'null'
      e.progressive = progressiveSizes !== 'null'
      e.refresh(true, e.progressive ? progressiveSizes : undefined)
      if (!progressive) await fontsSettled()
      t('layout')
      // Everything else that comes on demand has its room in the layout already, and only has to be
      // here to be drawn.
      await code
      t('drawing code')
      return e
    })
  }

  get selectionKey() {
    return String(this.doc.selection())
  }

  get commandsHere() {
    return !!this.module.hasOnDemand()
  }

  /** Loads the code that makes and changes styles (engine/onDemand.ts), which `saveStyle` and `styleInfo` need, and the format painter's. */
  loadCommands(): Promise<void> {
    return loadOnDemand('word', this.module)
  }

  /** What a style would be like, or null when it can't be made. */
  styleInfo(draft: StyleDraft): StyleInfo | null {
    const info = this.doc.styleInfo(JSON.stringify(draft))
    return info ? (JSON.parse(info) as StyleInfo) : null
  }

  /** What there is to refer to and what the caret is in, or null until `loadCommands` is done. */
  references(): References | null {
    const found = this.doc.references()
    return found ? (JSON.parse(found) as References) : null
  }

  /** Opens what the content control the caret is in is picked from, at a place on screen. Set by the document editor. */
  openControl: ((at: { x: number; y: number }) => void) | null = null

  /** Checks or unchecks the check box the caret is in. */
  async toggleCheckBox() {
    const key = this.state.control?.key
    await this.loadCommands()
    if (this.disposed || !key || this.state.control?.key !== key) return
    const now = JSON.parse(this.doc.controls(false) ?? 'null') as ControlInfo | null
    this.run({ cmd: 'control', draft: { do: 'check', key, on: !now?.checked } })
  }

  /** Puts a picture in a picture control: the one with `key`, or the caret's. */
  fillPicture(key: string | undefined, bytes: Uint8Array, contentType: string, width: number, height: number): boolean {
    return this.refreshIf(this.doc.fillPicture(key, bytes, contentType, width, height))
  }

  subscribeVisiblePage = (f: () => void) => {
    this.visiblePageListeners.add(f)
    return () => {
      this.visiblePageListeners.delete(f)
    }
  }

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
    const overlayOnly = cmd.cmd === 'setMarks' || cmd.cmd === 'patchMarks'
    if (!overlayOnly) this.finishProgressive()
    if (cmd.cmd === 'insertText' && typeof cmd.text === 'string' && !/[\uD800-\uDFFF]/.test(cmd.text)) {
      const collapsedText =
        !this.state.hasSelection && !this.overlay.rects.length && !this.state.image && !this.state.drawing
      this.doc.insertText(cmd.text)
      this.refresh(false, undefined, collapsedText && !cmd.text.includes('\n') && !cmd.text.includes('\r'))
      return null as T
    }
    const out = JSON.parse(this.doc.command(JSON.stringify(cmd))) as T
    let external: string[] = []
    if ((cmd.cmd === 'undo' || cmd.cmd === 'redo') && out === true) external = JSON.parse(this.doc.takeExternalSteps()) as string[]
    if (overlayOnly) this.refreshOverlay()
    else this.refresh()
    if (external.length) this.externalSteps?.(external, cmd.cmd as 'undo' | 'redo')
    this.ran(cmd.cmd, out)
    return out
  }

  copyFormat() {
    return this.run<string | null>({ cmd: 'copyFormat' })
  }

  paintFormat(look: string, elsewhere: boolean) {
    return this.run<boolean>({ cmd: 'paintFormat', look, elsewhere })
  }

  /** Does something to a comment the engine keeps. Answers its id, or null when it isn't there any more. */
  comment(op: CommentOp): string | null {
    this.finishProgressive()
    const id = this.doc.comment(JSON.stringify(op)) ?? null
    this.refresh()
    return id
  }

  /** Runs a command from outside the page (the inspector, the outline) and scrolls to where the caret goes. */
  runAndReveal<T = unknown>(cmd: Record<string, unknown> & { cmd: string }, where: 'near' | 'top' = 'near'): T {
    this.willReveal?.(where)
    return this.run<T>(cmd)
  }

  /** Fetches caret, selection, picture frame, and focus band without serializing body marks. */
  private loadOverlay() {
    const raw = JSON.parse(this.doc.overlayCore()) as Omit<Overlay, 'marks'> & { marksKey?: string }
    const key = raw.marksKey ?? null
    if (key !== this.marksKey) {
      this.marksKey = key
      this.markWindow = null
      this.allMarksCache = null
    }
    this.overlay = new OverlayView(raw, this.readAllMarks)
  }

  /** Body marks intersecting pages `[from, to]` (0-based), cached by `(marksKey, from, to)`. */
  marksInWindow(from: number, to: number): OverlayMark[] {
    if (!this.marksKey || this.disposed || !this.sizes.length) return EMPTY_MARKS
    const lo = Math.max(0, from)
    const hi = Math.max(lo, Math.min(to, this.sizes.length - 1))
    if (this.markWindow && this.markWindow.key === this.marksKey && this.markWindow.from === lo && this.markWindow.to === hi) {
      return this.markWindow.marks
    }
    const marks = JSON.parse(this.doc.marksInPages(lo, hi)) as OverlayMark[]
    this.markWindow = { key: this.marksKey, from: lo, to: hi, marks }
    return marks
  }

  /** Body marks covering `page` (0-based), reusing the active page window cache when in range. */
  marksOnPage(page: number): OverlayMark[] {
    if (!this.marksKey || this.disposed || !this.sizes.length) return EMPTY_MARKS
    if (this.markWindow && this.markWindow.key === this.marksKey && page >= this.markWindow.from && page <= this.markWindow.to) {
      return this.markWindow.marks
    }
    if (this.allMarksCache && this.allMarksCache.key === this.marksKey) {
      return this.allMarksCache.marks
    }
    return JSON.parse(this.doc.marksInPages(page, page)) as OverlayMark[]
  }

  /** Lazy full-document marks list for `overlay.marks` consumers; avoided on hot render paths. */
  private allMarks(): OverlayMark[] | undefined {
    if (!this.marksKey || this.disposed) return undefined
    if (this.allMarksCache && this.allMarksCache.key === this.marksKey) return this.allMarksCache.marks
    const lastPage = Math.max(0, this.sizes.length - 1)
    const marks = JSON.parse(this.doc.marksInPages(0, lastPage)) as OverlayMark[]
    this.allMarksCache = { key: this.marksKey, marks }
    return marks
  }

  /** Marks changed without altering layout, pages, selection, or toolbar state. */
  private refreshOverlay() {
    if (this.disposed) return
    this.loadOverlay()
    this.notify()
  }

  /** The document's tracked changes, in document order. */
  revisions(): Revision[] {
    const cached = this.revisionList
    if (cached?.revision === this.revision || this.disposed) return cached?.list ?? NO_REVISIONS
    // Most edits leave every tracked change as it was: keep the same list, unparsed.
    const version = this.doc.revisionsVersion()
    if (cached?.version === version) {
      cached.revision = this.revision
      return cached.list
    }
    this.revisionList = { revision: this.revision, version, list: JSON.parse(this.doc.revisions()) as Revision[] }
    return this.revisionList.list
  }

  /** Accepts or rejects every tracked change, as one undoable change; returns how many there were. Needs `loadCommands`. */
  resolveRevisions(accept: boolean): number {
    return this.run<number>({ cmd: 'resolveRevisions', accept })
  }

  /** Accepts or rejects one tracked change, as one undoable change; returns how many marks went. Needs `loadCommands`. */
  resolveRevision(index: number, accept: boolean): number {
    return this.run<number>({ cmd: 'resolveRevision', index, accept })
  }

  /** Turns recording tracked changes on or off, as `author` (saved with the document). */
  setTracking(on: boolean, author: string) {
    this.run({ cmd: 'setAuthor', name: author })
    this.run({ cmd: 'setTracking', on })
  }

  /** Says whose edits these are, for the tracked changes they make and any made before there was a name. */
  setAuthor(name: string) {
    this.run({ cmd: 'setAuthor', name })
  }

  /** Shows tracked changes with their marks, or the text as it would be with them all accepted. */
  showMarkup(show: boolean) {
    this.run({ cmd: 'showMarkup', show })
  }

  /** Selects a tracked change's text on the page; false if it has nowhere to go. */
  selectRevision(index: number): boolean {
    return this.runAndReveal<boolean>({ cmd: 'selectRevision', index })
  }

  /** Cached `doc.paraFormat()` JSON; skips WASM round-trips during plain single-line typing. */
  paraFormatRaw(): string {
    if (this.disposed) return ''
    if (this.cachedParaFormat?.version === this.paraFormatVersion) return this.cachedParaFormat.raw
    const raw = this.doc.paraFormat() ?? ''
    if (raw) this.cachedParaFormat = { version: this.paraFormatVersion, raw }
    return raw
  }

  /** Cached `doc.shapeInfo()` JSON; skips WASM round-trips while typing inside a text box. */
  shapeInfoRaw(): string {
    if (this.disposed) return ''
    if (this.cachedShapeInfo?.version === this.shapeInfoVersion) return this.cachedShapeInfo.raw
    const raw = this.doc.shapeInfo() ?? ''
    if (raw) this.cachedShapeInfo = { version: this.shapeInfoVersion, raw }
    return raw
  }

  /**
   * Cached `doc.controls(false)` JSON for the inspector; skips WASM round-trips while typing
   * inside `'text'` / `'other'` content controls. Because `text`/`empty` are not kept up to date
   * across plain typing in those controls, those two fields are stripped for `'text'` / `'other'`
   * so callers cannot observe stale text-control content.
   */
  controlSettingsRaw(): string {
    if (this.disposed) return ''
    if (this.cachedControlSettings?.version === this.controlInfoVersion) return this.cachedControlSettings.raw
    const raw = this.doc.controls(false) ?? ''
    if (!raw) return ''
    let stored = raw
    if (this.state.control?.kind === 'text' || this.state.control?.kind === 'other') {
      const parsed = JSON.parse(raw) as ControlInfo
      parsed.text = ''
      parsed.empty = false
      stored = JSON.stringify(parsed)
    }
    this.cachedControlSettings = { version: this.controlInfoVersion, raw: stored }
    return stored
  }

  /** Cached `doc.pageSetup()` JSON; skips WASM round-trips during plain typing in single-section docs. */
  pageSetupRaw(): string | null {
    if (this.disposed) return null
    if (this.cachedPageSetup?.version === this.pageSetupVersion) return this.cachedPageSetup.raw
    const raw = this.doc.pageSetup()
    let sections = 2
    const m = /"sections"\s*:\s*(\d+)/.exec(raw)
    if (m) sections = Number(m[1]) || 1
    this.cachedPageSetup = { version: this.pageSetupVersion, raw, sections }
    return raw
  }

  /** Brings layout, overlay and state up to date and tells subscribers. */
  refresh(force = false, sizesOverride?: string, plainInsert = false) {
    if (this.disposed) return
    const prevState = this.state
    const before = this.revision
    if (sizesOverride !== undefined) {
      this.sizes = JSON.parse(sizesOverride)
      this.lastPaginationVersion = -1
      const revision = this.doc.revision()
      if (force || revision !== before) {
        this.revision = force ? Math.max(revision, before + 1) : revision
      }
    } else {
      const pagVer = this.doc.layoutStep()
      const revision = this.doc.revision()
      if (force || pagVer !== this.lastPaginationVersion) {
        this.sizes = JSON.parse(this.doc.pageSizes())
        this.lastPaginationVersion = pagVer
      }
      if (force || revision !== before) {
        this.revision = force ? Math.max(revision, before + 1) : revision
      }
    }
    // An equation came in without the math font (typed, pasted, from a collaborator): send it.
    // The code that takes it comes on demand, and laying out again then asks for the font.
    if (this.module.hasOnDemand()) sendMathFontIfWanted(this.module, this.mathFontArrived)
    this.loadOverlay()
    const state = JSON.parse(this.doc.state()) as WordState & { pages: number }
    // (The caret can have come into a content control, whose code these ask for.)
    sendOnDemandIfWanted('word', this.module, this.onDemandArrived)
    // The page the caret (or selected picture) is on.
    const page = this.overlay.caret?.[0] ?? this.overlay.image?.[0] ?? this.overlay.drawing?.[0] ?? this.overlay.rects[0]?.[0] ?? this.state.page.current - 1
    state.page = { current: Math.min(page, state.pages - 1) + 1, total: state.pages }
    this.state = state
    if (!plainInsert || force) {
      this.paraFormatVersion++
      this.shapeInfoVersion++
      this.controlInfoVersion++
      this.pageSetupVersion++
    } else {
      if (prevState.textBox !== state.textBox || prevState.drawing !== state.drawing || prevState.image !== state.image) {
        this.shapeInfoVersion++
      }
      if (
        prevState.control?.key !== state.control?.key ||
        prevState.control?.kind !== state.control?.kind ||
        (state.control && state.control.kind !== 'text' && state.control.kind !== 'other')
      ) {
        this.controlInfoVersion++
      }
      if (prevState.headerFooter !== state.headerFooter || !this.cachedPageSetup || this.cachedPageSetup.sections > 1) {
        this.pageSetupVersion++
      }
    }
    const maxPage = Math.max(1, state.pages)
    if (this.visiblePage > maxPage) {
      this.visiblePage = maxPage
      for (const f of this.visiblePageListeners) f()
    }
    this.notify(true)
  }

  /** Whether only the first blocks are laid out so far. */
  get partial() {
    return this.progressive
  }

  /** Finishes laying out a large document whose first blocks opened progressively. */
  finishProgressive() {
    if (!this.progressive) return
    this.progressive = false
    this.cancelProgressive?.()
    const sizes = this.doc.layoutComplete()
    if (sizes !== 'null') this.refresh(true, sizes)
  }

  /** Give the prefix a frame on screen before laying out the rest of the document. */
  progressivePainted() {
    if (!this.progressive || this.cancelProgressive) return
    const finish = () => this.finishProgressive()
    // Frames can stop in a hidden view. Keep the old deadline as a fallback.
    const timer = window.setTimeout(finish, 400)
    // The first callback precedes paint and the next can run before that paint reaches the
    // screen after a slow open. Leave a frame to interact with the prefix before paginating.
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => {
        frame = requestAnimationFrame(finish)
      })
    })
    this.cancelProgressive = () => {
      cancelAnimationFrame(frame)
      window.clearTimeout(timer)
      this.cancelProgressive = null
    }
  }

  /** Draws a page directly as escaped HTML, with any new styles synced, for the screen. `null` when unchanged. */
  paintHtml(page: number, force = true): string | null {
    const html = this.media.renderPinned((peek, retry) => this.doc.paintHtml(page, force || retry, this.styles.prefix, peek))
    sendOnDemandIfWanted('word', this.module, this.onDemandArrived)
    const newStyles = this.doc.takeNewStyles()
    if (newStyles) this.styles.add(JSON.parse(newStyles))
    // Mapped for a dark page while there is one; printing and exporting draw with paintStandalone.
    return html == null ? null : darkHtml(html, undefined, undefined, this.media.beside)
  }

  /** Whether something was drawn as a box, its code not being here yet. */
  get waitsForCode(): boolean {
    return !this.disposed && this.module.onDemandWanted()
  }

  /**
   * Whether everything drawn so far was drawn whole. If not, the code for it is loaded first, so
   * draw again: for what draws a page once, such as an export. Fails if it can't be loaded.
   */
  async drewWhole(): Promise<boolean> {
    if (!this.waitsForCode) return true
    try {
      await loadOnDemand('word', this.module)
      // What was drawn without its code can have equations, which were waiting to ask for their font.
      if (!this.disposed && this.doc.hasMath()) await giveMathFont(this.module)
    } catch (err) {
      throw new Error(`Something in this document couldn’t be drawn. ${CANT_LOAD}`, { cause: err })
    }
    this.onDemandArrived()
    return false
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
    if (this.input) focusInPlace(this.input)
  }

  /** Where the caret is, for the others while shared (collab/session.ts). */
  presence(): string {
    return this.doc.collabPresence()
  }

  /** Where someone else's caret and selection show, from their `presence`. */
  remoteOverlay(at: unknown): Pick<Overlay, 'caret' | 'caretW' | 'rects'> {
    return (JSON.parse(this.doc.remoteOverlay(JSON.stringify(at))) as Overlay | null) ?? { rects: [] }
  }

  insertLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][]) {
    this.doc.insertLinkedTable(tag, JSON.stringify(rows))
    this.refresh()
  }

  updateLinkedTable(tag: string, rows: import('../sheets/engine').RangeCellSnapshot[][]): boolean {
    return this.refreshIf(this.doc.updateLinkedTable(tag, JSON.stringify(rows)))
  }

  insertLinkedImage(tag: string, bytes: Uint8Array, contentType: string, width: number, height: number, name: string) {
    this.doc.insertLinkedImage(tag, bytes, contentType, width, height, name)
    this.refresh()
  }

  updateLinkedImage(tag: string, bytes: Uint8Array, contentType: string): boolean {
    return this.refreshIf(this.doc.updateLinkedImage(tag, bytes, contentType))
  }

  /**
   * Puts `bytes` in place of the picture `media` as one undoable change. `reshape`: the new height
   * over width when the picture's shape changed. The new media id, or null if the picture is gone.
   */
  replaceMedia(media: string, bytes: Uint8Array, contentType: string, reshape?: number): string | null {
    return this.refreshIf(this.doc.replaceMedia(media, bytes, contentType, reshape ?? 0) ?? null)
  }

  clearLinkTag(tag: string): boolean {
    return this.refreshIf(this.doc.clearLinkTag(tag))
  }

  linkedTags(): string[] {
    return JSON.parse(this.doc.linkedTags()) as string[]
  }

  insertMath(tag: string, ommlXml: string): boolean {
    return this.refreshIf(this.doc.insertMath(tag, ommlXml))
  }

  updateSelectedMath(tag: string, ommlXml: string): boolean {
    return this.refreshIf(this.doc.updateSelectedMath(tag, ommlXml))
  }

  protected override beforeDispose() {
    stopWaiting('word', this.onDemandArrived)
    this.cancelProgressive?.()
    this.visiblePageListeners.clear()
    this.marksKey = null
    this.markWindow = null
    this.allMarksCache = null
    this.revisionList = null
    this.cachedParaFormat = null
    this.cachedShapeInfo = null
    this.cachedControlSettings = null
    this.cachedPageSetup = null
  }
}
