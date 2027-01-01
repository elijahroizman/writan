// Messages between the PDF editor and its PDFium worker. Coordinates are in "display points":
// PDF points on the page as shown (after its rotation), measured from the top-left corner.

import type { PdfAnnotationObject } from '@embedpdf/models'
import type { DarkPage } from '../../../engine/pageColorMap'
import type { PageGlyphs } from '../text/model'
import type { GlyphFontInput } from '../../../lib/pdf/client'

/** Lower runs first. */
export const Priority = {
  /** Something the user just did (rotate, save, add a highlight). */
  action: 0,
  /** Pages on screen; add the distance from the middle of the window so the centre draws first. */
  visible: 10,
  tiles: 20,
  text: 30,
  /** Find follows the visible page and its text, but precedes off-screen drawings and scan checks. */
  search: 35,
  nearby: 40,
  thumbnails: 50,
  /** Recognizing text on scanned pages in the background. */
  ocr: 70,
} as const

export interface Box {
  x: number
  y: number
  w: number
  h: number
}

export interface PageInfo {
  /** Size as displayed, in points. */
  width: number
  height: number
  /** Quarter turns clockwise (0–3). */
  rotation: number
  /** The page dictionary's object number: follows the page when pages move. */
  key: number
}

export interface DocMeta {
  title?: string
  author?: string
  producer?: string
  version?: string
}

export interface OpenResult {
  pages: PageInfo[]
  meta: DocMeta
  encrypted: boolean
  /** The PDF has fillable form fields (AcroForm or XFA). */
  hasForm: boolean
  /** The PDF has a certificate signature that fits its bytes, so any change to them makes it invalid. */
  signed: boolean
  /** How many files are attached to the document itself (not to a mark on a page). */
  attachments: number
  /** The file lets the person who opened it add and change comments. */
  comments: boolean
  /** The file has layers. `maybe`: it has packed objects they could be in (see Api.hasLayers). */
  layered: 'yes' | 'maybe' | 'no'
  /** The file was damaged: it opened with the pages that were whole, and this many others were lost. `cut`: it ended early. */
  recovered?: { pages: number; lost: number; cut: boolean }
}

export interface GrayBitmap {
  width: number
  height: number
  /** Packed 8-bit luminance pixels (row-major, 1 byte per pixel). */
  data: ArrayBuffer
}

/** A strip of a drawing: an ImageBitmap where the worker can make one, otherwise raw RGBA. */
export interface Band {
  y: number
  height: number
  image?: ImageBitmap
  data?: ArrayBuffer
}

/** Layers shown (true) or hidden (false) by id (see Layer), unlike the file shows them when it opens. */
export type Layers = Record<number, boolean>

/** A drawing. Its size can be smaller than asked for, when a picture on the page is too big to decode at that size: stretch it to fit. */
export interface Bitmap {
  width: number
  height: number
  photo?: boolean
  bands: Band[]
}

export interface OutlineItem {
  /** Its place among all of the file's bookmarks, which stays when others go. */
  id: number
  title: string
  page?: number
  y?: number
  url?: string
  children: OutlineItem[]
}

export type FieldKind = 'text' | 'checkbox' | 'radio' | 'combo' | 'list' | 'button' | 'signature' | 'other'

export interface Field {
  kind: FieldKind
  name: string
  value: string
  checked: boolean
  readOnly: boolean
  multiline: boolean
  password: boolean
  /** The most characters a text field takes. */
  maxLength?: number
  /** A list where several options can be selected at once. */
  multiple: boolean
  fontSize: number
  /** Text fields: how many quarter turns clockwise its text is drawn at, on the page as shown. */
  turns?: number
  options: { label: string; selected: boolean }[]
}

/**
 * A file attached to the PDF: to the document itself (`index`, its place in the document's
 * list), or to a mark on a page (`key`, the page's key, and `nth`, its place among the page's marks
 * that hold files).
 */
export interface AttachedFile {
  index?: number
  key?: number
  nth?: number
  name: string
  /** In bytes, when the PDF says. */
  size?: number
  description?: string
}

/** A layer (optional content group): its object number, its name (several can share one), and whether it shows when the file opens. */
export interface Layer {
  id: number
  /** The layers that turn off when this one is turned on. */
  others?: number[]
  /** The file says it can't be switched. */
  locked?: boolean
  name: string
  shown: boolean
}

export interface Annot {
  id: string
  type: number
  box: Box
  /** Links: an internal page (0-based) or a web address. */
  link?: { page?: number; y?: number; url?: string }
  field?: Field
  /** A file-attachment mark's file. */
  file?: AttachedFile
  /** Its object number, 0 when it has none (or for a link or form field). */
  num?: number
  /** The engine's object, passed back when moving, resizing or deleting. */
  raw: PdfAnnotationObject
}

/** What the names begin with that the worker makes up for annotations without one (nameMarks). Crash recovery can't go by those: a page copied again can have other numbers. */
export const GIVEN_NAME = 'Writan '

/** Which mark on a page: its /NM, and its object number for a file that uses an /NM twice. */
export interface MarkRef {
  id: string
  num?: number
}

/** What a comment says, as the file has it: each entry is absent when the mark has none. */
export interface NoteText {
  contents?: string
  /** When it was changed, as a PDF date. */
  modified?: string
  /** The same text with formatting (/RC), which readers show instead of `contents`. */
  rich?: string
}

/** A comment or a reply as it's written: its new name, and what it says. */
export interface NewReply {
  id: string
  author: string
  contents: string
  /** As a PDF date. */
  date: string
}

/** What removeMarks took out, to put back. */
export interface RemovedMarks {
  marks: MarkRef[]
  /** Replies to those marks that stayed, and what each replied to. */
  moved: { mark: MarkRef; to: MarkRef }[]
}

/**
 * A fillable form field on a page, as the Form section counts it: text, check box, radio button,
 * combo or list, and not read-only. Each widget is one entry, so a field shown in several places
 * appears once for each.
 */
export interface FormFieldState {
  /** The field's name, shared by its widgets and a radio group's buttons; an unnamed widget's own id. */
  group: string
  filled: boolean
  /** Where the widget is on the page, as `Annot.box`. */
  box: Box
}

/** A search match on a page: the glyph ids it covers (text/model.ts), and boxes over it. */
export interface Match {
  /** Ids [start, start + count), or `ids` when they aren't in a row. */
  start: number
  count: number
  ids?: number[]
  boxes: Box[]
}

/** The glyph ids a match covers. */
export const matchIds = (m: Match): number[] => m.ids ?? Array.from({ length: m.count }, (_, i) => m.start + i)

/** Whether the Form section counts a widget's field: one the user can fill in, not a button or signature. */
export const fillable = (f: Field | undefined): f is Field => !!f && !f.readOnly && f.kind !== 'button' && f.kind !== 'other' && f.kind !== 'signature'

/** Whether a fillable field has an answer. The worker's formFields reads the same from PDFium. */
export const fieldFilled = (f: Field) =>
  f.kind === 'checkbox' || f.kind === 'radio' ? f.checked : f.kind === 'combo' || f.kind === 'list' ? f.options.some((o) => o.selected) : !!f.value.trim()

/** A page's fillable fields among its annotations, as formFields reads them. */
export const formFieldsOf = (annots: Annot[]): FormFieldState[] =>
  annots.flatMap((a) => (fillable(a.field) ? [{ group: a.field.name || a.id, filled: fieldFilled(a.field), box: a.box }] : []))

export interface PageTextStats {
  /** It has text in a math font. */
  math?: boolean
  index: number
  charCount: number
  nonWhitespaceCount: number
  /** Share of the page (0–1) under pictures. */
  imageCoverage: number
  /** Share of the page (0–1) covered by its characters; measured only on pages that are mostly a picture. */
  textCoverage: number
  /** It has invisible text, as a scan has once it's been read; looked for only on pages that are mostly a picture. */
  textLayer?: boolean
  /** The files that marks on the page hold, when any. */
  files?: AttachedFile[]
}

/** A run of characters in one format, for rebuilding the page as a Word document. */
export interface LayoutSpan {
  text: string
  /** Left edge and width (display points); the baseline's y. */
  x: number
  w: number
  baseline: number
  size: number
  font?: string
  /** The PDF describes the font as one with serifs, or with letters all as wide. */
  serif?: boolean
  mono?: boolean
  bold: boolean
  italic: boolean
  /** `RRGGBB`. */
  color?: string
  link?: string
  /** Which of the page's `glyphs` each character is, -1 for a space. */
  g?: number[]
}

/** The upright characters of a page with math, in the order they're drawn. */
export interface MathGlyphs {
  fonts: string[]
  /** Nine numbers for each: the box around its ink (left, top, right, bottom), where it stands, its size, its code, and which of `fonts` it's in. */
  chars: number[]
}

/** Characters that sit together on one baseline: a word, a line, or a line's part between two wide gaps. */
export interface LayoutFragment {
  x: number
  y: number
  w: number
  h: number
  baseline: number
  size: number
  rtl: boolean
  spans: LayoutSpan[]
  /** Drawn invisibly, as a scan's text layer is. */
  invisible?: boolean
  /** Clockwise turn in degrees (270 reads bottom to top, 90 top to bottom); omitted when upright. */
  angle?: number
}

/** A thin horizontal or vertical rule: underlines, table borders, dividers. */
export interface LayoutRule extends Box {
  /** `RRGGBB` color, omitted when black. */
  color?: string
}

/** A filled and/or stroked rectangular box: table shading, callout boxes, banners. */
export interface LayoutBox extends Box {
  /** `RRGGBB` fill color, when filled and not white. */
  fill?: string
  /** `RRGGBB` stroke color, when stroked. */
  stroke?: string
  /** Stroke thickness in display points, when stroked. */
  strokeWidth?: number
}

/** A form field for the Word writer to make a content control of. */
export interface LayoutField extends Box {
  kind: FieldKind
  name: string
  value: string
  checked: boolean
  multiline: boolean
  size: number
  options: string[]
}

/** A picture on the page, drawn on its own, or a drawing (chart, diagram) taken with its labels. */
export interface LayoutPicture {
  box: Box
  width: number
  height: number
  /** RGBA pixels. */
  data: ArrayBuffer
  figure: boolean
  /** A drawing without its labels, which are text over it. */
  bare?: boolean
  /** A drawing behind the page's text, without any of it. */
  behind?: boolean
  /** An annotation, or a field Word has nothing for, drawn on its own: over the page, or a highlight under its text. */
  mark?: 'over' | 'under'
}

/** Text typed on the page (a free text annotation), in its box. */
export interface LayoutNote extends Box {
  text: string
  size: number
  font: string
  bold: boolean
  italic: boolean
  align: 'left' | 'center' | 'right'
  color?: string
  fill?: string
}

/** Tablextract's row boundaries for the Word writer, in display points (`tableHints.ts`). */
export interface TableHint {
  bbox: number[]
  drawn: boolean
  rows: string[]
  last: string
}

export interface PageLayout {
  width: number
  height: number
  fragments: LayoutFragment[]
  pictures: LayoutPicture[]
  /** Thin lines: underlines and table borders. */
  rules: LayoutRule[]
  /** Filled and/or stroked rectangular boxes: table shading, callouts, banners. */
  boxes: LayoutBox[]
  /** Every area filled with a color, white included, in the order they're painted. */
  paint?: (Box & { fill: string })[]
  glyphs?: MathGlyphs
  /** The form's fields, but for buttons and signatures. */
  fields?: LayoutField[]
  notes?: LayoutNote[]
}

/** A form field's or text box's text and how it's set (office-pdf's `TextBoxInput` says what each means). */
export interface TextBox {
  text: string
  width: number
  height: number
  family: 'Arial' | 'Times New Roman' | 'Courier New'
  bold: boolean
  italic: boolean
  size: number
  color: string
  align: number
  middle: boolean
  wrap: boolean
  /** Draw text that doesn't fit smaller, rather than cut it off. */
  shrink?: boolean
  pad: number
  comb?: number
  selected?: number[]
  background?: string
  border?: string
  borderWidth?: number
}

/** Text an edit wrote that PDFium has no font for. `PdfEngine` draws it and answers with `drawText`. */
export interface UndrawnText {
  /** The page's key and the annotation's id. */
  key: number
  id: string
  /** Which edit it was: a drawing that comes after a newer edit is dropped. */
  token: number
  box: TextBox
}

export interface TextDrawing {
  key: number
  id: string
  token: number
  /** One page, the size of the box. */
  pdf: ArrayBuffer
}

/** Methods take a page's `key` (see PageInfo), except where they take a position in the document. */
export interface Api {
  /** With `shown`, to read what the pages show with those layers switched: content in hidden layers is left out. */
  open(bytes: ArrayBuffer, password: string, shown?: Layers): OpenResult
  /**
   * Render `rect` (display points; whole page when omitted) at `scale` device pixels per point.
   * With `dark`, for a dark page: every color but the pictures' turned over (engine/pageColors.ts).
   * `layers` shows (true) or hides (false) layers, unlike the file does when it opens.
   * A whole page with a picture too big to decode at `scale` comes back smaller (see Bitmap).
   */
  render(key: number, scale: number, rect: Box | null, dark?: DarkPage | null, highlight?: Box | null, layers?: Layers | null): Bitmap
  /** Render a single-channel luminance buffer for OCR without main-thread canvas readback. */
  renderGrayscale(key: number, scale: number, rect: Box | null): GrayBitmap
  /** Every character's code, box and direction, for the selection (text/model.ts). */
  glyphs(key: number): PageGlyphs
  pageTextStats(key: number): PageTextStats
  /** Statistics for the first of `keys` and as many after it as fit in a short time, in order: ask again for the rest. */
  pageTextStatsBatch(keys: number[]): PageTextStats[]
  documentTextStats(checkLayout?: boolean): PageTextStats[]
  /**
   * The page's text with its formatting, pictures and lines, for converting it to Word. With
   * `pictures`, it draws each picture, which changes what the page shows until it's opened
   * again: only call it on a document opened for the conversion.
   */
  layout(key: number, pictures: boolean, math?: boolean): PageLayout
  annotations(key: number): Annot[]
  /**
   * The fillable form fields on the first of `keys` and on as many after it as fit in a short
   * time, in order: ask again for the rest. Lighter than `annotations`: it reads only the widgets.
   */
  formFields(keys: number[]): FormFieldState[][]
  createAnnotation(key: number, annot: PdfAnnotationObject, image: ArrayBuffer | null): string
  /** `was`: how it is now, to find it by when its made-up name isn't its name any more. */
  updateAnnotation(key: number, annot: PdfAnnotationObject, was?: PdfAnnotationObject): void
  /** Remove an annotation; the returned token restores it (see restoreAnnotation). */
  removeAnnotation(key: number, annot: PdfAnnotationObject): number
  restoreAnnotation(token: number): string
  /** Change what a comment says and nothing else about the mark. Returns what it said. */
  setNote(key: number, mark: MarkRef, text: NoteText): NoteText
  addReply(key: number, to: MarkRef, reply: NewReply): MarkRef
  /** Add a mark with a comment: a highlight, or a note on its own. With nothing to say, it's only signed. */
  addComment(key: number, annot: PdfAnnotationObject, note: NewReply): MarkRef
  /** Take marks off the page, with their popups. A reply to one of them then replies to what that one replied to. */
  removeMarks(key: number, marks: MarkRef[]): RemovedMarks
  /** Put them back exactly as they were. */
  restoreMarks(key: number, removed: RemovedMarks): void
  setField(key: number, annot: PdfAnnotationObject, value: { text: string } | { checked: boolean } | { option: number; selected?: boolean }): false | 'drawn' | 'undrawn'
  /** Draw a filled-in field everywhere it shows, and get the keys of those pages. Goes after a setField that says 'undrawn'. */
  drawField(key: number, annot: PdfAnnotationObject): number[]
  /** Put drawings on the annotations whose text PDFium couldn't draw. */
  drawText(drawings: TextDrawing[]): void
  search(key: number, query: string, matchCase: boolean): Match[]
  /**
   * Matches on the first of `keys` and on as many after it as fit in a short time. `searched` is
   * how many of `keys` were searched, in order: ask again for the rest.
   * With `firstHit`, return after finding matches on one page, before searching another candidate.
   */
  searchBatch(keys: number[], query: string, matchCase: boolean, firstHit?: boolean): { hits: { key: number; matches: Match[] }[]; searched: number }
  outline(): OutlineItem[]
  rotate(keys: number[], quarterTurns: number): PageInfo[]
  move(key: number, to: number): PageInfo[]
  /**
   * Copy a page after itself. Its form fields get names of their own: `names`, by the ones they're
   * copied from, or new ones, which come back so a recovered document can be given the same.
   */
  duplicate(key: number, names?: Record<string, string>): { pages: PageInfo[]; names: Record<string, string> }
  insertBlank(at: number, width: number, height: number): PageInfo[]
  insertPdf(at: number, bytes: ArrayBuffer, password?: string): { pages: PageInfo[]; count: number }
  insertPdfs(at: number, files: { name: string; bytes: ArrayBuffer }[]): { pages: PageInfo[]; count: number }
  /** Delete pages; the returned token puts them back (see restorePages). */
  deletePages(keys: number[]): { pages: PageInfo[]; token: number }
  restorePages(token: number): PageInfo[]
  extract(keys: number[]): ArrayBuffer
  /** The files attached to the document itself. Those on marks come with each page's PageTextStats. */
  attachments(): AttachedFile[]
  /** An attached file's bytes. */
  attachment(file: AttachedFile): ArrayBuffer
  /** Whether the file has layers, for one whose objects are packed. */
  hasLayers(): boolean
  /** The document's layers, read from the file. */
  layers(): Layer[]
  /** Get drawings with these layers switched ready (see render), or say why that can't be done. With none switched, let go of what they needed. */
  switchLayers(changes: Layers): void
  save(): ArrayBuffer
  /** A copy with form fields and annotations made part of the page, so they can't be changed, and the layers in `shown` switched. */
  flatten(saved?: ArrayBuffer, shown?: Layers): ArrayBuffer
  /** Bytes of WebAssembly memory in use, for diagnostics. */
  memory(): number
}

export type Method = keyof Api

export type Request = { id: number; method: Method; args: unknown[]; priority: number } | { cancel: number }

export type Response = { id: number; result?: unknown; error?: { message: string; code?: number }; undrawn?: UndrawnText[]; blank?: string }

/** A `PageFont` charset: Latin beyond Western Europe, Greek, Cyrillic and Hebrew, all in one font. */
export const WESTERN = 0

/** A font the text of a PDF needs from outside the file. */
export interface FontWant {
  /** WESTERN, or PDFium's number for Japanese (128), Korean (129), simplified (134) or traditional Chinese (136). */
  charset: number
  /** The PDF font whose text needs it, when the file doesn't say what script that is in. */
  face?: string
}

/** A font for text whose own isn't in the file. */
export interface PageFont {
  /** As in `FontWant`. */
  charset: number
  name: string
  /** TrueType or OpenType. */
  data: Uint8Array
}

/** A font to have made, and the bundled font its letters are drawn in when that has them. */
export type GlyphsWanted = Omit<GlyphFontInput, 'font'> & { family: TextBox['family'] }

/** The worker asks for the computer's fonts while it opens a file; `FontAnswer` gives them. */
export interface FontAsk {
  ask: number
  /** As in `FontWant`, without WESTERN: the worker has that font's address. */
  charsets: number[]
  /** Fonts to have made, for text in other scripts (otherScripts.ts). */
  make: GlyphsWanted[]
}

export interface FontAnswer {
  answer: number
  fonts: PageFont[]
  /** Each font of `make`, and the letters it lacks because no font has them. Empty when they couldn't be made. */
  made: { font: Uint8Array; missing: string }[]
}

export interface Boot {
  boot: true
  module?: WebAssembly.Module
  wasmUrl: string
}
