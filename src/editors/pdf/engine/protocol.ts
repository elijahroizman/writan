// Messages between the PDF editor and its PDFium worker. Coordinates are in "display points":
// PDF points on the page as shown (after its rotation), measured from the top-left corner.

import type { PdfAnnotationObject } from '@embedpdf/models'
import type { DarkPage } from '../../../engine/pageColorMap'

/** Lower runs first. */
export const Priority = {
  /** Something the user just did (rotate, save, add a highlight). */
  action: 0,
  /** Pages on screen; add the distance from the middle of the window so the centre draws first. */
  visible: 10,
  tiles: 20,
  text: 30,
  nearby: 40,
  thumbnails: 50,
  search: 60,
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

export interface Bitmap {
  width: number
  height: number
  bands: Band[]
}

/** A line-ish run of text for the selectable text layer. */
export interface TextRun {
  text: string
  /** PDFium character index for each UTF-16 unit of `text` (spaces between words may be synthetic). */
  map: number[]
  box: Box
  /** Text runs downwards (vertical writing or a rotated line). */
  vertical?: boolean
  /** One word recognized from the page's picture; `map` is empty because PDFium has no such characters. */
  ocr?: boolean
}

export interface OutlineItem {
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
  fontSize: number
  options: { label: string; selected: boolean }[]
}

export interface Annot {
  id: string
  type: number
  box: Box
  /** Links: an internal page (0-based) or a web address. */
  link?: { page?: number; y?: number; url?: string }
  field?: Field
  /** The engine's object, passed back when moving, resizing or deleting. */
  raw: PdfAnnotationObject
}

export interface SearchHit {
  page: number
  boxes: Box[]
}

export interface PageTextStats {
  index: number
  charCount: number
  nonWhitespaceCount: number
  /** Share of the page (0–1) under pictures. */
  imageCoverage: number
  /** Share of the page (0–1) covered by its characters; measured only on pages that are mostly a picture. */
  textCoverage: number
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
  bold: boolean
  italic: boolean
  /** `RRGGBB`. */
  color?: string
  link?: string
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
}

/** A picture on the page, drawn on its own, or a drawing (chart, diagram) taken with its labels. */
export interface LayoutPicture {
  box: Box
  width: number
  height: number
  /** RGBA pixels. */
  data: ArrayBuffer
  figure: boolean
}

export interface PageLayout {
  width: number
  height: number
  fragments: LayoutFragment[]
  pictures: LayoutPicture[]
  /** Thin lines: underlines and table borders. */
  rules: Box[]
}

/** Methods take a page's `key` (see PageInfo), except where they take a position in the document. */
export interface Api {
  open(bytes: ArrayBuffer, password: string): OpenResult
  /**
   * Render `rect` (display points; whole page when omitted) at `scale` device pixels per point.
   * With `dark`, for a dark page: every color but the pictures' turned over (engine/pageColors.ts).
   */
  render(key: number, scale: number, rect: Box | null, dark?: DarkPage | null): Bitmap
  /** Render a single-channel luminance buffer for OCR without main-thread canvas readback. */
  renderGrayscale(key: number, scale: number, rect: Box | null): GrayBitmap
  text(key: number): TextRun[]
  pageTextStats(key: number): PageTextStats
  /** Statistics for the first of `keys` and as many after it as fit in a short time, in order: ask again for the rest. */
  pageTextStatsBatch(keys: number[]): PageTextStats[]
  documentTextStats(): PageTextStats[]
  /** Tight boxes around characters [start, start + count). */
  textBoxes(key: number, start: number, count: number): Box[]
  /**
   * The page's text with its formatting, pictures and lines, for converting it to Word. With
   * `pictures`, it draws each picture, which changes what the page shows until it's opened
   * again: only call it on a document opened for the conversion.
   */
  layout(key: number, pictures: boolean): PageLayout
  annotations(key: number): Annot[]
  createAnnotation(key: number, annot: PdfAnnotationObject, image: ArrayBuffer | null): string
  updateAnnotation(key: number, annot: PdfAnnotationObject): void
  /** Remove an annotation; the returned token restores it (see restoreAnnotation). */
  removeAnnotation(key: number, annot: PdfAnnotationObject): number
  restoreAnnotation(token: number): string
  setField(key: number, annot: PdfAnnotationObject, value: { text: string } | { checked: boolean } | { option: number }): void
  search(key: number, query: string, matchCase: boolean): Box[][]
  /**
   * Matches on the first of `keys` and on as many after it as fit in a short time. `searched` is
   * how many of `keys` were searched, in order: ask again for the rest.
   */
  searchBatch(keys: number[], query: string, matchCase: boolean): { hits: { key: number; boxes: Box[][] }[]; searched: number }
  outline(): OutlineItem[]
  rotate(keys: number[], quarterTurns: number): PageInfo[]
  move(key: number, to: number): PageInfo[]
  duplicate(key: number): PageInfo[]
  insertBlank(at: number, width: number, height: number): PageInfo[]
  insertPdf(at: number, bytes: ArrayBuffer, password?: string): { pages: PageInfo[]; count: number }
  /** Delete pages; the returned token puts them back (see restorePages). */
  deletePages(keys: number[]): { pages: PageInfo[]; token: number }
  restorePages(token: number): PageInfo[]
  extract(keys: number[]): ArrayBuffer
  save(): ArrayBuffer
  /** A copy with form fields and annotations made part of the page, so they can't be changed. */
  flatten(): ArrayBuffer
  /** Bytes of WebAssembly memory in use, for diagnostics. */
  memory(): number
}

export type Method = keyof Api

export type Request = { id: number; method: Method; args: unknown[]; priority: number } | { cancel: number }

export type Response = { id: number; result?: unknown; error?: { message: string; code?: number } }

export interface Boot {
  boot: true
  module?: WebAssembly.Module
  wasmUrl: string
}
