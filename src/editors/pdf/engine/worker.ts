/// <reference lib="webworker" />
// One PDFium (WebAssembly) instance per open PDF. Requests are queued by priority, so drawing
// the visible pages always comes before thumbnails or search, and the editor can cancel work
// for pages that scrolled away before it starts.

import { BOLD_NAME, ITALIC_NAME, PLAIN_NAME } from './fontNames'
import { rectangles } from './paths'
import { PdfiumNative } from '@embedpdf/engines/pdfium'
import type { PdfAnnotationObject, PdfDocumentObject, PdfPageObject, PdfBookmarkObject, PdfLinkTarget, PdfWidgetAnnoObject, Rect } from '@embedpdf/models'
import { AppearanceMode, PDF_FORM_FIELD_FLAG, PDF_FORM_FIELD_TYPE, PdfActionType, PdfAnnotationFlags, PdfAnnotationName, PdfAnnotationReplyType, PdfAnnotationSubtype, PdfPageFlattenFlag, PdfPageFlattenResult, PdfZoomMode } from '@embedpdf/models'
import { init } from '@embedpdf/pdfium'
import { mergeBoxes, mergeFigureRows, overlaps, unionBox } from './boxes'
import { compact } from './compact'
import { forgetSecurity, type Security } from './crypt'
import { canDrawPhotos, compose, drawPhoto, forgetPhotos, jpegFacts, jpegStreams, plainImageStream, type JpegStream, type Matrix, type Photo } from './photo'
import { dropRemoved, REMOVED } from './marks'
import { repairMetadata } from './metadata'
import { packObjects, usesObjectStreams } from './pack'
import { pagesRemoved } from './pages'
import { recoverFile } from './recover'
import { GIVEN_NAME, Priority, WESTERN } from './protocol'
import { PixelMap, type DarkPage } from '../../../engine/pageColorMap'
import { COPY_KEYS, LayerCopies, layersOn, LiveObjects, newLayers, type NewLayer, type Objects } from './layerCopies'
import { attachedFile, hasLayers, HIDDEN_KEY, hideLayers, keepLayers, LAYER_KEYS, LayeredFile, openReader, readLayers, States, type Source } from './layers'
import { adoptFields, ALIAS, concat, dropXfa, find, JOIN, joinFields, ownResources, parse, prepareImport } from './relink'
import { searchFold } from './searchText'
import { readPdfDate } from '../notes'
import { buildPageText, GLYPH_ADDED, GLYPH_HYPHEN, idBoxes, textOf, type PageGlyphs } from '../text/model'
import liberationSansUrl from '../../../engine/fonts/pdf/LiberationSans-Regular.ttf?url'
import { fontKey, isDict, scanFonts, unreadable, type CutLigature, type FontScan } from './fontScan'
import { byCode, glyphFonts, joinedSides, lastSection, otherFonts, withFonts, withoutFonts, type Placed, type Undo } from './otherScripts'
import type { Annot, Api, AttachedFile, Band, Bitmap, Boot, Box, DocMeta, Field, FontAnswer, FontAsk, FontWant, FormFieldState, GrayBitmap, LayoutBox, LayoutField, LayoutNote, MathGlyphs, LayoutFragment, LayoutPicture, LayoutRule, LayoutSpan, Layer, Layers, MarkRef, Match, Method, NewReply, NoteText, OpenResult, OutlineItem, PageInfo, PageLayout, PageFont, PageTextStats, RemovedMarks, Request, Response, TextBox, TextDrawing, UndrawnText } from './protocol'

type Module = Awaited<ReturnType<typeof init>>

interface PageCtx {
  pagePtr: number
  withFormHandle<T>(fn: (form: number) => T): T
  getTextPage(): number
  release(): void
}
interface DocCtx {
  docPtr: number
  acquirePage(index: number): PageCtx
  pageCache: { forceReleaseAll(): void }
}
/** The parts of PdfiumNative we reach into: its document cache and helpers that aren't public API. */
interface NativeInternals {
  cache: { getContext(id: string): DocCtx | undefined; updateConfig(config: { maxPagesPerDocument: number; pageTtl: number }): void }
  readPageBoxes(docPtr: number, index: number, boxPtr: number): PdfPageObject['boxes']
  convertPagePointToDevicePoint(doc: PdfDocumentObject, page: PdfPageObject, p: { x: number; y: number }): { x: number; y: number }
  getAnnotationByName(pagePtr: number, id: string): number
  setAppearanceFromPdf(docPtr: number, annot: number, pdf: ArrayBuffer): boolean
  setPageAnnoRect(doc: PdfDocumentObject, page: PdfPageObject, annot: number, rect: Rect): boolean
  exportAnnotationAppearanceAsPdf(doc: PdfDocumentObject, page: PdfPageObject, annot: PdfAnnotationObject): { toPromise(): Promise<ArrayBuffer> }
}

const DOC_ID = 'doc'
const FLAT_ID = 'flat'
/** What the open document was unlocked with, to open copies of it. */
let openPassword = ''
let mod: Module
let engine: PdfiumNative
let internals: NativeInternals
let doc: PdfDocumentObject | null = null
/** Holds deleted pages so undo can put them back. */
let trashDoc = 0
let nextToken = 1
/** `annots`: the object numbers of each page's annotations, by their place. */
const deletedPages = new Map<number, { at: number[]; trashIndices: number[]; nums: number[]; annots: number[][]; popups: [popup: number, mark: number][][]; layers: number[][] | null }>()
const removedAnnots = new Map<number, { page: number; annot: PdfAnnotationObject; appearance: ArrayBuffer | null; turn?: number[] }>()

const ctx = () => {
  const c = internals.cache.getContext(DOC_ID)
  if (!c) throw new Error('No document is open')
  return c
}
/** Page dictionaries' object numbers → current index. Requests name pages this way, so a render
 *  queued before a page moved still draws the right page. */
let byKey = new Map<number, number>()
const page = (key: number) => {
  // An edit from before its page was deleted and brought back still has the key it had then.
  const index = byKey.get(key) ?? byKey.get(cameBackAs(key))
  const p = index === undefined ? undefined : doc?.pages[index]
  if (!p) throw Object.assign(new Error('That page is gone'), { code: -1 })
  return p
}
const indexOf = (key: number) => page(key).index
/** The key a deleted page has now, if undo brought it back. */
function cameBackAs(key: number): number {
  for (let i = 0; restoredPages.has(key) && !byKey.has(key) && i < 1000; i++) key = restoredPages.get(key)!
  return key
}
const task = async <T>(t: { toPromise(): Promise<T> }): Promise<T> => {
  try {
    return await t.toPromise()
  } catch (err) {
    const reason = (err as { reason?: { message?: string; code?: number } }).reason
    throw Object.assign(new Error(reason?.message ?? String(err)), { code: reason?.code })
  }
}

// ── Scratch memory
const scratch = (bytes: number) => mod.pdfium.wasmExports.malloc(bytes)
const free = (ptr: number) => mod.pdfium.wasmExports.free(ptr)
const getF = (ptr: number) => mod.pdfium.getValue(ptr, 'float')
const getD = (ptr: number) => mod.pdfium.getValue(ptr, 'double')

/** Emscripten's heap views (the package's types leave them out). */
const heap = () => mod.pdfium as unknown as { HEAPU8: Uint8Array<ArrayBuffer>; HEAPF32: Float32Array<ArrayBuffer> }

const toBox = (r: Rect): Box => ({ x: r.origin.x, y: r.origin.y, w: r.size.width, h: r.size.height })
const toRect = (b: Box): Rect => ({ origin: { x: b.x, y: b.y }, size: { width: b.w, height: b.h } })

/** Re-read the page list after the page tree changed (and drop PDFium's cached page handles). */
function readPages(): PageInfo[] {
  const c = ctx()
  c.pageCache.forceReleaseAll()
  forgetPages()
  const count = mod.FPDF_GetPageCount(c.docPtr)
  const size = scratch(8)
  const boxPtr = scratch(16)
  const pages: PdfPageObject[] = []
  for (let index = 0; index < count; index++) {
    mod.FPDF_GetPageSizeByIndexF(c.docPtr, index, size)
    pages.push({
      index,
      size: { width: getF(size), height: getF(size + 4) },
      rotation: mod.EPDF_GetPageRotationByIndex(c.docPtr, index),
      objectNumber: mod.EPDFDoc_GetPageObjectNumberByIndex(c.docPtr, index),
      boxes: internals.readPageBoxes(c.docPtr, index, boxPtr),
    })
  }
  free(size)
  free(boxPtr)
  setPages(pages)
  return pages.map(info)
}

function setPages(pages: PdfPageObject[]) {
  doc!.pages = pages
  doc!.pageCount = pages.length
  byKey = new Map(pages.map((p) => [p.objectNumber || -1 - p.index, p.index]))
}

const info = (p: PdfPageObject): PageInfo => ({ width: p.size.width, height: p.size.height, rotation: p.rotation, key: p.objectNumber || -1 - p.index })

// ── Rendering

let hasForms = false

function openForm(pagePtr: number, docPtr = ctx().docPtr) {
  const info = mod.PDFiumExt_OpenFormFillInfo()
  const handle = mod.PDFiumExt_InitFormFillEnvironment(docPtr, info)
  mod.FORM_OnAfterLoadPage(pagePtr, handle)
  return {
    handle,
    close() {
      mod.FORM_OnBeforeClosePage(pagePtr, handle)
      mod.PDFiumExt_ExitFormFillEnvironment(handle)
      mod.PDFiumExt_CloseFormFillInfo(info)
    },
  }
}

// ── Text whose font isn't in the file

/**
 * Fonts for text whose own isn't in the file, by charset (FontWant). PDFium keeps the first font it
 * picks for a document, so `open` finds out which the file needs and has them before PDFium reads a
 * page. At most one for each of the five charsets; they go with the worker.
 */
const pageFonts = new Map<number, PageFont>()
/** The charsets asked for already, found or not. Each settles once that's known. */
const askedCharsets = new Map<number, Promise<void>>()
/** The file's fonts that need one of those, by `faceKey`, for the open file. Two of one name can need different ones. */
const fontFaces = new Map<string, number[]>()
const MAX_FACES = 64
/** What `scanFonts` makes of a file, once the fonts it needs are here. Started as soon as the file arrives. */
const fontScans = new WeakMap<ArrayBuffer, Promise<FontScan>>()
const fontAnswers = new Map<number, (answer: Omit<FontAnswer, 'answer'>) => void>()
let fontAsks = 0
/** PDFium's form code guesses a script from what's typed (Chinese for curly quotes): it gets none while filling in. */
let fillingForm = false

const isEastAsian = (charset: number) => charset === 128 || charset === 129 || charset === 134 || charset === 136

/** A font's name as PDFium asks for it: without its style, and Arial as Helvetica. */
function faceKey(name: string): string {
  let key = name.replace(/^[A-Z]{6}\+/, '').toLowerCase().replace(/[^a-z0-9]/g, '')
  for (let before = ''; before !== key; ) {
    before = key
    key = key.replace(/(bold|italic|oblique|regular|roman|medium|light|mt|ps)$/, '')
  }
  return { arial: 'helvetica', timesnew: 'times', couriernew: 'courier' }[key] ?? key
}

function inflate(data: Uint8Array, limit: number): Promise<Uint8Array | null> {
  return readAll(new Blob([data as Uint8Array<ArrayBuffer>]).stream().pipeThrough(new DecompressionStream('deflate')), limit)
}

async function readAll(stream: ReadableStream<Uint8Array>, limit: number): Promise<Uint8Array | null> {
  const reader = stream.getReader()
  const parts: Uint8Array[] = []
  let total = 0
  try {
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      parts.push(value)
      total += value.length
      if (total > limit) {
        void reader.cancel().catch(() => {})
        return null
      }
    }
  } catch {
    // A stream cut short: what came out of it.
    if (!total) return null
  }
  return concat(parts)
}

/** The files that was started for, also once `open` has used it. */
const scanned = new WeakSet<ArrayBuffer>()
function scanFor(bytes: ArrayBuffer, password: string): Promise<FontScan> {
  scanned.add(bytes)
  let scan = fontScans.get(bytes)
  if (!scan) {
    // The bundled font is sent for as soon as a page is found to need it.
    scan = scanFonts(new Uint8Array(bytes), inflate, password, (want) => want.charset === WESTERN && askForFonts([want])).catch((err) => {
      console.warn('Reading the fonts of this PDF failed', err)
      return unreadable(new Uint8Array(bytes))
    })
    void scan.then(({ wants }) => askForFonts(wants))
    fontScans.set(bytes, scan)
  }
  return scan
}

/** What a save takes out again: the fonts `getPageFonts` put in the open copy of the file. */
let fontUndo: Undo = []
/** Letters of the open file that no font on this computer has, though its fonts in other scripts need them. */
let lacking = ''
/** Whether to look for text that has no font when a page is first drawn, and the pages looked at. */
let watchBlanks = false
const blankChecked = new Set<number>()
/** Names of the open file's fonts that aren't in it and don't say what their codes stand for. */
let unknownFonts = new Set<string>()
/** The open file's ligatures that PDFium gives no letters for. */
let ligatures: FontScan['ligatures'] = new Map()
/** And those the file itself says are only their last letter. */
let cutLigatures: FontScan['cutLigatures'] = new Map()
const MAX_CHECKED = 4096
/** Pages drawn since, which are looked at once nothing more urgent waits (lookForBlanks). */
const blankTodo = new Set<number>()

/** Settles once the open file's fonts from outside it are here. Pages wait for that, but opening the file doesn't. */
let fontsReady: Promise<void> | null = null

/** Before PDFium opens `bytes`: get the fonts its text needs from outside it. Returns what to open: the file, or a copy with a font added. */
async function getPageFonts(bytes: ArrayBuffer, password: string): Promise<ArrayBuffer> {
  let scan = await scanFor(bytes, password)
  fontScans.delete(bytes)
  fontUndo = []
  lacking = ''
  // A damaged file is read as PDFium makes it out, and so is one whose letters have to be found on its pages.
  const file = scan.unread || scan.others ? asPdfiumReads(bytes, password) : null
  if (scan.unread && file) scan = { ...(await scanFonts(file, inflate).catch(() => unreadable(file))), security: scan.security }
  const { wants } = scan
  askForFonts(wants)
  fontsReady = wants.length
    ? Promise.all(wants.map((w) => askedCharsets.get(w.charset))).then(() => {
        if (pageFonts.size) watchFonts()
      })
    : null
  fontFaces.clear()
  for (const { charset, face } of wants) {
    if (!face || fontFaces.size >= MAX_FACES) continue
    // An East Asian font goes first: those have Greek, Cyrillic and Latin letters too.
    const charsets = fontFaces.get(faceKey(face)) ?? []
    if (!charsets.includes(charset)) fontFaces.set(faceKey(face), isEastAsian(charset) ? [charset, ...charsets] : [...charsets, charset])
  }
  watchBlanks = wants.length > 0 || scan.others || scan.unknown.size > 0
  unknownFonts = scan.unknown
  ligatures = scan.ligatures
  cutLigatures = scan.cutLigatures
  blankChecked.clear()
  blankTodo.clear()
  if (!scan.others || !file) return bytes
  await fontsReady
  try {
    return await withOtherFonts(bytes, file, await scan.security())
  } catch (err) {
    console.warn('Making a font for this PDF failed', err)
    return bytes
  }
}

/** The file saved by PDFium: whole, unencrypted, and its objects numbered as before. Null when it can't open it. */
function asPdfiumReads(bytes: ArrayBuffer, password: string): Uint8Array | null {
  try {
    return decrypted(new Uint8Array(bytes), password)
  } catch {
    return null
  }
}

/** `bytes` with fonts for its text in Arabic and other scripts (otherScripts.ts). `file` is the same as PDFium saved it. */
async function withOtherFonts(bytes: ArrayBuffer, file: Uint8Array, security: Security | null | undefined): Promise<ArrayBuffer> {
  const fonts = await otherFonts(file, inflate)
  if (!fonts.length) return bytes
  const coded = await byCode(file, fonts, inflate)
  const sides = coded && joinedSides(charactersOf(coded.file), fonts, coded.codes)
  const { made } = await askMain({ charsets: [], make: glyphFonts(fonts, coded?.codes, sides ?? undefined) })
  lacking = made.length ? made.map((m) => m.missing).join('') : fonts.flatMap((f) => [...f.codes.values()].map((c) => c.text)).join('')
  if (made.length !== fonts.length || security === null) return bytes
  const out = withFonts(new Uint8Array(bytes), file, fonts, made.map((m) => m.font), security)
  fontUndo = out.undo
  return out.file.buffer
}

/** Every page's characters and where they are, from a file only read for that. */
function* charactersOf(file: Uint8Array): Generator<Placed[]> {
  const source = openSource(file, '')
  const buf = scratch(40)
  try {
    for (let i = 0; i < mod.FPDF_GetPageCount(source.docPtr); i++) {
      let page = mod.FPDF_LoadPage(source.docPtr, i)
      if (!page) continue
      // The text of form fields and notes counts only once it's part of the page.
      if (mod.FPDFPage_GetAnnotCount(page) > 0 && mod.FPDFPage_Flatten(page, 0) === 1) {
        mod.FPDF_ClosePage(page)
        page = mod.FPDF_LoadPage(source.docPtr, i)
      }
      const text = mod.FPDFText_LoadPage(page)
      const out: Placed[] = []
      for (let c = 0, n = mod.FPDFText_CountChars(text); c < n; c++) {
        if (mod.FPDFText_IsGenerated(text, c) === 1 || !mod.FPDFText_GetCharOrigin(text, c, buf, buf + 8) || !mod.FPDFText_GetMatrix(text, c, buf + 16)) continue
        const [a, b] = [getF(buf + 16), getF(buf + 20)]
        const length = Math.hypot(a, b) || 1
        out.push({ char: String.fromCodePoint(mod.FPDFText_GetUnicode(text, c) || 32), x: getD(buf), y: getD(buf + 8), dx: a / length, dy: b / length, em: mod.FPDFText_GetFontSize(text, c) * length })
      }
      mod.FPDFText_ClosePage(text)
      mod.FPDF_ClosePage(page)
      yield out
    }
  } finally {
    free(buf)
    source.close()
  }
}

/** The characters a TrueType or OpenType font has, as pairs of where each run of them starts and ends. */
function charactersIn(font: Uint8Array): Uint32Array {
  const v = new DataView(font.buffer, font.byteOffset, font.byteLength)
  const runs: number[] = []
  try {
    let cmap = 0
    for (let i = 0; i < v.getUint16(4); i++) if (v.getUint32(12 + 16 * i) === 0x636d6170 /* cmap */) cmap = v.getUint32(12 + 16 * i + 8)
    for (let i = 0; cmap && i < v.getUint16(cmap + 2); i++) {
      const at = cmap + v.getUint32(cmap + 4 + 8 * i + 4)
      if (v.getUint16(at) === 12) {
        for (let g = 0; g < v.getUint32(at + 12); g++) runs.push(v.getUint32(at + 16 + 12 * g), v.getUint32(at + 20 + 12 * g))
      } else if (v.getUint16(at) === 4) {
        const segments = v.getUint16(at + 6)
        for (let g = 0; g < segments; g += 2) runs.push(v.getUint16(at + 16 + segments + g), v.getUint16(at + 14 + g))
      }
    }
  } catch {
    // A table cut short: what came before.
  }
  return Uint32Array.from(runs)
}
const fontCharacters = new WeakMap<PageFont, Uint32Array>()

/** Whether one of the fonts given to PDFium has a character. */
function hasCharacter(code: number): boolean {
  for (const font of pageFonts.values()) {
    let runs = fontCharacters.get(font)
    if (!runs) fontCharacters.set(font, (runs = charactersIn(font.data)))
    for (let i = 0; i < runs.length; i += 2) if (code >= runs[i] && code <= runs[i + 1]) return true
  }
  return false
}

/** Text rendering modes that draw nothing: invisible, and only a clipping path. */
const INVISIBLE = new Set([3, 7])

/** Looks at the next page of `blankTodo`, and tells the reader if some of it can't be shown. Once is enough. */
function lookForBlanks() {
  const [key] = blankTodo
  blankTodo.delete(key)
  if (!doc || !byKey.has(key)) return
  if (blankChecked.size >= MAX_CHECKED) blankChecked.clear()
  blankChecked.add(key)
  const pc = ctx().acquirePage(indexOf(key))
  try {
    const blank = findBlanks(key, pc)
    if (!blank) return
    watchBlanks = false
    blankTodo.clear()
    self.postMessage({ id: 0, blank } satisfies Response)
  } catch (err) {
    console.warn('Looking for text without a font failed', err)
  } finally {
    pc.release()
  }
}

/** The letters on a page that aren't drawn, since their font isn't in the file and nobody here has one with them. */
function findBlanks(key: number, pc: PageCtx): string {
  const text = pc.getTextPage()
  /** Whether each font is one PDFium has to find a font for, and one that doesn't say what its codes are. */
  const outside = new Map<number, { outside: boolean; unknown: boolean }>()
  const found = new Set<string>()
  for (let i = 0, n = mod.FPDFText_CountChars(text); i < n && found.size < 50; i++) {
    const code = mod.FPDFText_GetUnicode(text, i)
    const unmapped = unknownFonts.size > 0 && mod.FPDFText_HasUnicodeMapError(text, i) === 1
    const char = code ? String.fromCodePoint(code) : ''
    if (!unmapped && !(NEEDS_FONT.test(char) && /[\p{L}\p{M}\p{N}]/u.test(char))) continue
    const object = mod.FPDFText_GetTextObject(text, i)
    // Invisible text, as a scanned page has over its picture, isn't meant to show.
    if (!object || INVISIBLE.has(mod.FPDFTextObj_GetTextRenderMode(object))) continue
    if (lacking.includes(char) && !unmapped) {
      found.add(char)
      continue
    }
    const font = mod.FPDFTextObj_GetFont(object)
    if (!font) continue
    let about = outside.get(font)
    if (!about) {
      const name = fontName((buf, len) => mod.FPDFFont_GetBaseFontName(font, buf, len))
      outside.set(font, (about = { outside: mod.FPDFFont_GetIsEmbedded(font) === 0 && !/symbol|dingbats/i.test(name), unknown: unknownFonts.has(fontKey(name)) }))
    }
    if (about.outside && (unmapped ? about.unknown : !hasCharacter(code))) found.add(unmapped ? '\ufffd' : char)
  }
  for (const char of blankAnnotations(page(key), pc)) found.add(char)
  return [...found].join('')
}

/** Letters no font here has, in a form field's answer or a text box whose drawing shows nothing. */
function blankAnnotations(p: PdfPageObject, pc: PageCtx): string[] {
  const form = hasForms ? openForm(pc.pagePtr) : null
  const out: string[] = []
  try {
    for (let i = mod.FPDFPage_GetAnnotCount(pc.pagePtr) - 1; i >= 0; i--) {
      const annot = mod.FPDFPage_GetAnnot(pc.pagePtr, i)
      if (!annot) continue
      const type = mod.FPDFAnnot_GetSubtype(annot)
      let text = ''
      if (type === PdfAnnotationSubtype.FREETEXT) text = annotString(annot, 'Contents')
      else if (type === PdfAnnotationSubtype.WIDGET && form) text = wide((buf, len) => mod.EPDFAnnot_GetFormFieldRawValue(form.handle, annot, buf, len))
      const letters = [...text].filter((c) => NEEDS_FONT.test(c) && /[\p{L}\p{N}]/u.test(c) && !hasCharacter(c.codePointAt(0)!))
      if (letters.length && drawsNothing(p, pc.pagePtr, annot)) out.push(...letters)
      mod.FPDFPage_CloseAnnot(annot)
    }
  } finally {
    form?.close()
  }
  return out
}

/** Whether an annotation's drawing is all one color inside its border. */
function drawsNothing(p: PdfPageObject, pagePtr: number, annot: number): boolean {
  const rect = scratch(16)
  let buffer = 0
  let matrix = 0
  try {
    if (!mod.EPDFAnnot_GetRect(annot, rect)) return false
    const [l, b, r, t] = [0, 4, 8, 12].map((o) => getF(rect + o))
    // Its box as the page is shown, from the top left.
    const [one, two] = [{ x: l, y: b }, { x: r, y: t }].map((point) => internals.convertPagePointToDevicePoint(doc!, p, point))
    const [left, top] = [Math.min(one.x, two.x), Math.min(one.y, two.y)]
    const [width, height] = [Math.abs(two.x - one.x), Math.abs(two.y - one.y)].map((n) => Math.min(1000, Math.ceil(n)))
    const edge = 3
    if (width <= 2 * edge || height <= 2 * edge) return false
    buffer = scratch(4 * width * height)
    matrix = scratch(24)
    heap().HEAPU8.fill(255, buffer, buffer + 4 * width * height)
    new Float32Array(heap().HEAPF32.buffer, matrix, 6).set([1, 0, 0, 1, -left, -top])
    const bitmap = mod.FPDFBitmap_CreateEx(width, height, 4, buffer, 4 * width)
    const drawn = mod.EPDF_RenderAnnotBitmap(bitmap, pagePtr, annot, AppearanceMode.Normal, matrix, 0x10)
    mod.FPDFBitmap_Destroy(bitmap)
    if (!drawn) return false
    const pixels = new Uint32Array(heap().HEAPU8.buffer, buffer, width * height)
    const first = pixels[edge * width + edge]
    for (let y = edge; y < height - edge; y++) for (let x = edge; x < width - edge; x++) if (pixels[y * width + x] !== first) return false
    return true
  } finally {
    free(rect)
    if (buffer) free(buffer)
    if (matrix) free(matrix)
  }
}

function askMain(ask: Omit<FontAsk, 'ask'>): Promise<Omit<FontAnswer, 'answer'>> {
  const id = ++fontAsks
  const answered = new Promise<Omit<FontAnswer, 'answer'>>((resolve) => fontAnswers.set(id, resolve))
  self.postMessage({ ask: id, ...ask } satisfies FontAsk)
  return answered
}

/** Starts getting the fonts that weren't asked for yet: the bundled one from here, and the computer's from the main thread. */
function askForFonts(wants: FontWant[]) {
  const charsets = [...new Set(wants.map((w) => w.charset))].filter((c) => !askedCharsets.has(c))
  if (charsets.includes(WESTERN)) askedCharsets.set(WESTERN, getWesternFont())
  const asking = charsets.filter((c) => c !== WESTERN)
  if (!asking.length) return
  const answered = askMain({ charsets: asking, make: [] }).then(({ fonts }) => {
    for (const font of fonts) if (asking.includes(font.charset)) pageFonts.set(font.charset, font)
  })
  for (const charset of asking) askedCharsets.set(charset, answered)
}

/**
 * Liberation Sans has Greek, Cyrillic, Hebrew and every Latin letter, with Arial's widths. It's bundled
 * a second time as TrueType, since unpacking the WOFF2 one would start the PDF exporter, and fetched
 * from here, since the main thread is busy while a file opens.
 */
async function getWesternFont() {
  try {
    const res = await fetch(liberationSansUrl, { signal: AbortSignal.timeout(10_000) })
    if (!res.ok) throw new Error(`Failed to fetch a font: ${res.status}`)
    pageFonts.set(WESTERN, { charset: WESTERN, name: 'Liberation Sans', data: new Uint8Array(await res.arrayBuffer()) })
  } catch (err) {
    console.warn('No font for this PDF', err)
  }
}

let watching = false
/** Has PDFium ask `pageFonts` for a font a file doesn't have, as the system's fonts. Most files need none, so this waits for one that does. */
function watchFonts() {
  if (watching) return
  watching = true
  const { addFunction, setValue, stringToUTF8, UTF8ToString } = mod.pdfium
  const map = (_: number, _weight: number, _italic: number, charset: number, _pitch: number, facePtr: number, exact: number) => {
    if (exact) setValue(exact, 0, 'i32')
    if (fillingForm) return 0
    if (isEastAsian(charset)) return pageFonts.has(charset) ? charset + 1 : 0
    const wanted = fontFaces.size ? fontFaces.get(faceKey(UTF8ToString(facePtr)))?.find((c) => pageFonts.has(c)) : undefined
    return wanted === undefined ? 0 : wanted + 1
  }
  const data = (_: number, handle: number, table: number, buffer: number, size: number) => {
    const font = pageFonts.get(handle - 1)?.data
    if (!font || table) return 0
    if (buffer && size >= font.length) heap().HEAPU8.set(font, buffer)
    return font.length
  }
  const name = (_: number, handle: number, buffer: number, size: number) => {
    const text = pageFonts.get(handle - 1)?.name ?? ''
    if (buffer && size > text.length) stringToUTF8(text, buffer, size)
    return text.length + 1
  }
  // FPDF_SYSFONTINFO: a version, then Release, EnumFonts, MapFont, GetFont, GetFontData, GetFaceName, GetFontCharset, DeleteFont.
  // PDFium does without those that are 0, and each of the others has to be compiled.
  const info = mod.pdfium.wasmExports.malloc(36)
  const calls = [0, 0, addFunction(map, 'iiiiiiii'), 0, addFunction(data, 'iiiiii'), addFunction(name, 'iiiii'), addFunction((_: number, handle: number) => handle - 1, 'iii'), 0]
  ;[1, ...calls].forEach((value, i) => setValue(info + 4 * i, value, 'i32'))
  mod.FPDF_SetSystemFontInfo(info)
}

// ── Drawings PDFium makes

/**
 * Showing a page makes PDFium draw each form field and mark on it that has no drawing (/AP) of
 * its own, into the document. Those are for the screen: settleDrawings takes them out again
 * before the document is copied or saved, so only looking at a page doesn't change it. This is
 * which annotations had none, by object number, for each page used so far, by its key. One with
 * only a rollover or down drawing isn't here: taking the normal one out would take those too.
 */
const undrawn = new Map<number, Set<number>>()
/** The keys of the pages used since settleDrawings last ran: only on those can PDFium have made drawings. A form can have thousands of fields. */
const toSettle = new Set<number>()
/**
 * Stands for an object number of an annotation kept in the page's list itself, which has none until
 * PDFium makes it an object: its place there, as a negative number. Places don't change, since what's
 * added goes last, and marks that were in the file aren't taken out (removeMarks).
 */
const inList = (place: number) => -1 - place
const noted = (set: ReadonlySet<number> | undefined, num: number, place: number) => !!set && (set.has(num) || set.has(inList(place)))
/** The fields filled in since the file was opened, by object number: their drawings stay, on every page. */
const filledFields = new Set<number>()
/** Of those, the ones filled in since the last save or copy: PDFium drew the answer only where it was filled in. */
const toRedraw = new Set<number>()
/**
 * Widgets with a drawing `drawText` made, by object number, and their field's. Drawing their field
 * again at a save would put PDFium's back, which leaves out letters it has no font for.
 */
const ownDrawings = new Map<number, number>()
/** The bit for a normal drawing in EPDFAnnot_GetAvailableAppearanceModes. It counts a check box whose state has none too. */
const HAS_NORMAL = 1
const MADE_KEY = 'PDFIUM_HasGeneratedAP'
/** Marks to redact that had no overlay, as `undrawn` has annotations: PDFium makes one of those too when it draws them. */
const noOverlay = new Map<number, Set<number>>()
const OVERLAY = 'RO'

/** Calls `fn` with each annotation on a page, its object number and its place in the page's list, without loading the page. */
function eachAnnot(index: number, fn: (annot: number, num: number, place: number) => void) {
  const { docPtr } = ctx()
  for (let i = mod.EPDFPage_GetAnnotCountRaw(docPtr, index) - 1; i >= 0; i--) {
    const annot = mod.EPDFPage_GetAnnotRaw(docPtr, index, i)
    if (!annot) continue
    try {
      fn(annot, mod.EPDFAnnot_GetObjectNumber(annot), i)
    } finally {
      mod.FPDFPage_CloseAnnot(annot)
    }
  }
}

/** Have every page looked at for annotations without a drawing before PDFium first uses it. */
function watchPages() {
  undrawn.clear()
  toSettle.clear()
  writtenIn.clear()
  noOverlay.clear()
  insertedParents.clear()
  insertedFieldPages.clear()
  filledFields.clear()
  toRedraw.clear()
  ownDrawings.clear()
  const c = ctx()
  const acquire = c.acquirePage.bind(c)
  c.acquirePage = (index) => {
    const p = doc?.pages[index]
    const key = p && info(p).key
    if (key !== undefined) toSettle.add(key)
    if (key !== undefined && !undrawn.has(key)) {
      const plain = new Set<number>()
      const bare = new Set<number>()
      const written = new Set<number>()
      eachAnnot(index, (annot, num, place) => {
        if (!num) written.add(place)
        if (!mod.EPDFAnnot_GetAvailableAppearanceModes(annot)) plain.add(num || inList(place))
        if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.REDACT && !mod.FPDFAnnot_HasKey(annot, OVERLAY)) bare.add(num || inList(place))
      })
      undrawn.set(key, plain)
      if (written.size) writtenIn.set(key, written)
      if (bare.size) noOverlay.set(key, bare)
    }
    const pc = acquire(index)
    if (onlyShown) takeOutHidden(pc.pagePtr)
    return pc
  }
}

/**
 * Fields that came in with inserted pages join the /AcroForm only when a save writes them there
 * (joinFields), and until then PDFium's form finds one only on a page it has been shown. Filling
 * one in then reaches only that page, and drawing its answer again elsewhere (redrawFilled) finds
 * no font, since the field's resources are in the /AcroForm-to-be too. So each inserted widget
 * that's part of a bigger field is noted here, by object number, when restoreParents links it to
 * its parent, and fillEverywhere fills such a field in a form shown every page it's on.
 */
const insertedParents = new Map<number, number>()
/** The keys of the pages each of those parents has widgets on. */
const insertedFieldPages = new Map<number, Set<number>>()

/** The object number of the field a widget belongs to, if it came in with inserted pages, or 0. */
const insertedField = (annot: number) => insertedParents.get(mod.EPDFAnnot_GetObjectNumber(annot)) ?? 0

/** Draw the answer on every page a filled-in field is on. A button keeps its own drawings, which it only switches between. */
function redrawFilled(form: number) {
  for (let i = mod.FPDF_GetPageCount(ctx().docPtr) - 1; i >= 0; i--) {
    eachAnnot(i, (annot) => {
      if (mod.FPDFAnnot_GetSubtype(annot) !== PdfAnnotationSubtype.WIDGET || !toRedraw.has(mod.EPDFAnnot_GetFormFieldObjectNumber(form, annot))) return
      if (ownDrawings.has(mod.EPDFAnnot_GetObjectNumber(annot))) return
      const kind = fieldKind[mod.FPDFAnnot_GetFormFieldType(form, annot)]
      if (kind === 'text' || kind === 'combo' || kind === 'list' || !(mod.EPDFAnnot_GetAvailableAppearanceModes(annot) & HAS_NORMAL)) mod.EPDFAnnot_GenerateFormFieldAP(annot)
    })
  }
  toRedraw.clear()
}

/** Get the drawings ready to copy or save: filled-in fields show their answer everywhere, and the
 *  ones PDFium made only to show a page go. It makes those again the next time it shows it. */
function settleDrawings() {
  const formInfo = filledFields.size ? mod.PDFiumExt_OpenFormFillInfo() : 0
  const form = formInfo && mod.PDFiumExt_InitFormFillEnvironment(ctx().docPtr, formInfo)
  try {
    if (toRedraw.size) redrawFilled(form)
    for (const key of toSettle) {
      const index = byKey.get(key)
      const nums = undrawn.get(key)
      const bare = noOverlay.get(key)
      if (index === undefined || (!nums?.size && !bare)) continue
      eachAnnot(index, (annot, num, place) => {
        if (noted(bare, num, place) && mod.FPDFAnnot_HasKey(annot, OVERLAY)) mod.EPDFAnnot_SetLinkedAnnot(annot, OVERLAY, 0)
        if (!noted(nums, num, place)) return
        if (mod.EPDFAnnot_GetAvailableAppearanceModes(annot)) {
          if (form && mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET && filledFields.has(mod.EPDFAnnot_GetFormFieldObjectNumber(form, annot) || insertedField(annot))) return
          mod.FPDFAnnot_SetAP(annot, AppearanceMode.Normal, 0)
        }
        // PDFium marks a link too, though it draws nothing for it.
        if (mod.FPDFAnnot_HasKey(annot, MADE_KEY)) mod.EPDFAnnot_SetLinkedAnnot(annot, MADE_KEY, 0)
      })
    }
    toSettle.clear()
  } finally {
    if (formInfo) {
      mod.PDFiumExt_ExitFormFillEnvironment(form)
      mod.PDFiumExt_CloseFormFillInfo(formInfo)
    }
  }
}

/** Remember that the user changed an annotation (`id` is its /NM), so its drawing stays. */
function keepDrawing(key: number, id: string) {
  const pc = ctx().acquirePage(indexOf(key))
  try {
    for (let i = mod.FPDFPage_GetAnnotCount(pc.pagePtr) - 1; i >= 0; i--) {
      const annot = mod.FPDFPage_GetAnnot(pc.pagePtr, i)
      if (!annot) continue
      try {
        if (annotString(annot, 'NM') !== id) continue
        if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET) {
          const form = openForm(pc.pagePtr)
          try {
            const field = mod.EPDFAnnot_GetFormFieldObjectNumber(form.handle, annot)
            filledFields.add(field)
            toRedraw.add(field)
            // Its new answer is drawn again, by PDFium or by drawText.
            for (const [num, of] of ownDrawings) if (of === field) ownDrawings.delete(num)
          } finally {
            form.close()
          }
        }
        undrawn.get(key)?.delete(mod.EPDFAnnot_GetObjectNumber(annot))
        undrawn.get(key)?.delete(inList(i))
        return
      } finally {
        mod.FPDFPage_CloseAnnot(annot)
      }
    }
  } finally {
    pc.release()
  }
}

const canMakeBitmaps = typeof createImageBitmap === 'function' && typeof ImageData === 'function'
/**
 * Big drawings are made in horizontal bands of about this many pixels. WebAssembly memory never
 * shrinks, so one full-page buffer would keep the worker at its biggest size for good.
 */
const BAND_PIXELS = 1 << 20

// ── Photo pages

/** Pages whose photo the web view couldn't draw (by `key:size of the JPEG`): PDFium draws them. */
const notPhotos = new Set<string>()
/** Whether each page's photo has a plain dictionary in the file (by `key:size:bytes from its middle`). */
const plainStreams = new Map<string, boolean>()
/** How long the open file is. PDFium keeps it in its memory, where the photos' dictionaries are read. */
let fileLength = 0
/** The open file's JPEG streams, listed the first time a page might be a photo. */
let fileJpegs: JpegStream[] | null = null

/**
 * Each page's answer from photoPage, by key, until the page changes: finding it means walking
 * the page's objects and copying and comparing its JPEG, which every drawing of the page (each
 * tile, the thumbnail) would do again. Holds at most this many pages, and photos' bytes.
 */
const photos = new Map<number, Photo | null>()
const PHOTO_PAGES = 24
const PHOTO_BYTES = 64 * 1024 * 1024
let photoBytes = 0

function forgetPhoto(key: number) {
  const photo = photos.get(key)
  if (photo) photoBytes -= photo.jpeg.length
  photos.delete(key)
}

function rememberPhoto(key: number, photo: Photo | null) {
  forgetPhoto(key)
  photos.set(key, photo)
  if (photo) photoBytes += photo.jpeg.length
  for (const oldest of photos.keys()) {
    if (photos.size <= PHOTO_PAGES && photoBytes <= PHOTO_BYTES) break
    forgetPhoto(oldest)
  }
}

/** Whether an object is in optional content (a layer), which PDFium may be hiding. */
function inLayer(obj: number): boolean {
  const name = scratch(64)
  const length = scratch(4)
  try {
    for (let i = mod.FPDFPageObj_CountMarks(obj) - 1; i >= 0; i--) {
      const mark = mod.FPDFPageObj_GetMark(obj, i)
      if (!mark || !mod.FPDFPageObjMark_GetName(mark, name, 64, length)) return true
      if (mod.pdfium.UTF16ToString(name) === 'OC') return true
    }
    return false
  } finally {
    free(name)
    free(length)
  }
}

/** See plainImageStream. */
function plainStream(key: number, jpeg: Uint8Array): boolean {
  const mid = jpeg.length >> 1
  const id = `${key}:${jpeg.length}:${jpeg.subarray(mid, mid + 16).join(',')}`
  let plain = plainStreams.get(id)
  if (plain === undefined) {
    const { filePtr } = ctx() as DocCtx & { filePtr?: number }
    const file = filePtr && fileLength ? heap().HEAPU8.subarray(filePtr, filePtr + fileLength) : null
    if (file) fileJpegs ??= jpegStreams(file)
    plain = !!file && plainImageStream(file, fileJpegs!, jpeg)
    plainStreams.set(id, plain)
  }
  return plain
}
/** Display units are scaled up this much when asking PDFium where a point lands, as it answers in whole units. */
const FINE = 1024

/** photoPage's answer, from the last time it was asked when the page hasn't changed since. */
function cachedPhotoPage(key: number, p: PdfPageObject): Photo | null {
  const known = photos.get(key)
  if (known !== undefined) {
    // Most recently used last.
    photos.delete(key)
    photos.set(key, known)
    return known
  }
  const photo = photoPage(key, p)
  rememberPhoto(key, photo)
  return photo
}

/**
 * The page as one JPEG photo the web view can draw just as PDFium would, or null. Anything else
 * that shows on the page (annotations, form fields, drawings, visible text), or anything about
 * the picture the web view might draw differently (a colour profile, CMYK, a mask, transparency,
 * a clip, EXIF turned), leaves the page to PDFium. Invisible text, as recognized text on a scan,
 * is fine.
 */
function photoPage(key: number, p: PdfPageObject): Photo | null {
  if (!canDrawPhotos || hasForms) return null
  const pc = ctx().acquirePage(p.index)
  const meta = scratch(28)
  const point = scratch(8)
  try {
    const pagePtr = pc.pagePtr
    if (mod.FPDFPage_GetAnnotCount(pagePtr) > 0) return null
    let image = 0
    const count = mod.FPDFPage_CountObjects(pagePtr)
    for (let i = 0; i < count; i++) {
      const obj = mod.FPDFPage_GetObject(pagePtr, i)
      const type = mod.FPDFPageObj_GetType(obj)
      if (type === 3 /* FPDF_PAGEOBJ_IMAGE */ && !image) image = obj
      else if (!(type === 1 /* FPDF_PAGEOBJ_TEXT */ && mod.FPDFTextObj_GetTextRenderMode(obj) === 3 /* invisible */)) return null
    }
    if (!image || mod.FPDFPageObj_HasTransparency(image) || inLayer(image)) return null
    const clip = mod.FPDFPageObj_GetClipPath(image)
    if (clip && mod.FPDFClipPath_CountPaths(clip) > 0) return null
    if (mod.FPDFImageObj_GetImageFilterCount(image) !== 1) return null
    const filter = scratch(16)
    try {
      if (mod.FPDFImageObj_GetImageFilter(image, 0, filter, 16) !== 10 || mod.pdfium.UTF8ToString(filter) !== 'DCTDecode') return null
    } finally {
      free(filter)
    }
    if (!mod.FPDFImageObj_GetImageMetadata(image, pagePtr, meta)) return null
    const width = mod.pdfium.getValue(meta, 'i32') >>> 0
    const height = mod.pdfium.getValue(meta + 4, 'i32') >>> 0
    const bpp = mod.pdfium.getValue(meta + 16, 'i32')
    const colorspace = mod.pdfium.getValue(meta + 20, 'i32')
    // FPDF_COLORSPACE_DEVICEGRAY and FPDF_COLORSPACE_DEVICERGB, 8 bits a component.
    const components = colorspace === 1 && bpp === 8 ? 1 : colorspace === 2 && bpp === 24 ? 3 : 0
    if (!components) return null
    const size = mod.FPDFImageObj_GetImageDataRaw(image, 0, 0)
    if (!size || notPhotos.has(`${key}:${size}`)) return null
    const raw = scratch(size)
    let jpeg: Uint8Array<ArrayBuffer>
    try {
      mod.FPDFImageObj_GetImageDataRaw(image, raw, size)
      jpeg = heap().HEAPU8.slice(raw, raw + size)
    } finally {
      free(raw)
    }
    const facts = jpegFacts(jpeg)
    if (!facts || facts.width !== width || facts.height !== height || facts.components !== components || facts.orientation !== 1) return null
    if (!plainStream(key, jpeg)) return null
    // Where the picture's corners land: PDFium places it in its unit square, its first row at the top.
    if (!mod.FPDFPageObj_GetMatrix(image, meta)) return null
    const m = [0, 4, 8, 12, 16, 20].map((o) => getF(meta + o)) as Matrix
    // PDFium answers in whole device units, so ask on a page FINE times the size and scale back.
    const across = Math.round(p.size.width * FINE)
    const down = Math.round(p.size.height * FINE)
    if (across < 1 || down < 1) return null
    const toDisplay = (u: number, v: number) => {
      const x = m[0] * u + m[2] * v + m[4]
      const y = m[1] * u + m[3] * v + m[5]
      if (!mod.FPDF_PageToDevice(pagePtr, 0, 0, across, down, 0, x, y, point, point + 4)) throw new Error('No page position')
      return [(mod.pdfium.getValue(point, 'i32') * p.size.width) / across, (mod.pdfium.getValue(point + 4, 'i32') * p.size.height) / down]
    }
    const [x0, y0] = toDisplay(0, 1)
    const [x1, y1] = toDisplay(1, 1)
    const [x2, y2] = toDisplay(0, 0)
    return { jpeg, width, height, toDisplay: [x1 - x0, y1 - y0, x2 - x0, y2 - y0, x0, y0] }
  } catch {
    return null
  } finally {
    free(meta)
    free(point)
    pc.release()
  }
}

/** The page drawn from its photo by the web view, or null when PDFium has to draw it. */
async function drawnPhoto(key: number, p: PdfPageObject, width: number, height: number, toDevice: Matrix): Promise<OffscreenCanvas | null> {
  const photo = cachedPhotoPage(key, p)
  if (!photo) return null
  try {
    return await drawPhoto(photo, width, height, toDevice)
  } catch (err) {
    notPhotos.add(`${key}:${photo.jpeg.length}`)
    rememberPhoto(key, null)
    console.warn('Drawing the page’s photo failed; PDFium draws it', err)
    return null
  }
}

/** The last dark page's pixel table, kept while its colors are. */
let pixels: { key: string; map: PixelMap } | null = null

function pixelMap(dark: DarkPage) {
  const key = `${dark.page.join()}/${dark.ink.join()}`
  if (pixels?.key !== key) pixels = { key, map: new PixelMap(dark) }
  return pixels.map
}

/** Whether a picture has see-through pixels, by page, object path, bounds and size. Cleared with the document. */
const seeThroughs = new Map<string, boolean>()
const MAX_SEE_THROUGHS = 2048

/**
 * Whether a picture lets the paper show through: a soft mask or an alpha channel, which
 * FPDFPageObj_HasTransparency doesn't see, shows in the picture drawn on its own.
 */
function seeThrough(docPtr: number, pagePtr: number, obj: number, id: string): boolean {
  if (mod.FPDFPageObj_HasTransparency(obj)) return true
  const known = seeThroughs.get(id)
  if (known !== undefined) return known
  let found = false
  // Decoding a huge JPEG 2000 picture whole can need more memory than PDFium has. One that big is
  // nearly always a photo or a scan, without see-through parts.
  const jpx = jpxSize(obj)
  const bitmap = jpx && jpx.w * jpx.h > JPX_MAX_PIXELS ? 0 : mod.FPDFImageObj_GetRenderedBitmap(docPtr, pagePtr, obj)
  if (bitmap) {
    try {
      if (mod.FPDFBitmap_GetFormat(bitmap) === 4 /* FPDFBitmap_BGRA */) {
        const width = mod.FPDFBitmap_GetWidth(bitmap)
        const height = mod.FPDFBitmap_GetHeight(bitmap)
        const stride = mod.FPDFBitmap_GetStride(bitmap)
        const buf = mod.FPDFBitmap_GetBuffer(bitmap)
        const bytes = heap().HEAPU8
        for (let y = 0; y < height && !found; y++) {
          for (let i = buf + y * stride + 3, end = i + width * 4; i < end; i += 4) {
            if (bytes[i] < 255) {
              found = true
              break
            }
          }
        }
      }
    } finally {
      mod.FPDFBitmap_Destroy(bitmap)
    }
  }
  if (seeThroughs.size >= MAX_SEE_THROUGHS) seeThroughs.clear()
  seeThroughs.set(id, found)
  return found
}

/**
 * Where the page's pictures are, in display points (left, top, right, bottom): a dark page
 * leaves them in their real colors. Pictures inside drawings (form XObjects) count too. One with
 * see-through parts (a logo) shows the paper through them, so it's mapped with the page.
 */
function pictureBoxes(pagePtr: number, p: PdfPageObject, key: number, docPtr = ctx().docPtr): [number, number, number, number][] {
  const out: [number, number, number, number][] = []
  const m = scratch(24)
  const rect = scratch(16)
  const point = scratch(8)
  try {
    // PDFium answers in whole device units, so ask on a page FINE times the size and scale back.
    const across = Math.round(p.size.width * FINE)
    const down = Math.round(p.size.height * FINE)
    if (across < 1 || down < 1) return out
    const toDisplay = (x: number, y: number) => {
      mod.FPDF_PageToDevice(pagePtr, 0, 0, across, down, 0, x, y, point, point + 4)
      return [(mod.pdfium.getValue(point, 'i32') * p.size.width) / across, (mod.pdfium.getValue(point + 4, 'i32') * p.size.height) / down]
    }
    // `path`: the object's index on the page, then in each drawing it's inside.
    const visit = (obj: number, toPage: Matrix, path: string, depth: number) => {
      const type = mod.FPDFPageObj_GetType(obj)
      if (type === 5 /* FPDF_PAGEOBJ_FORM */ && depth < 4) {
        if (!mod.FPDFPageObj_GetMatrix(obj, m)) return
        const inner = compose(toPage, [0, 4, 8, 12, 16, 20].map((o) => getF(m + o)) as Matrix)
        const n = mod.FPDFFormObj_CountObjects(obj)
        for (let i = 0; i < n; i++) visit(mod.FPDFFormObj_GetObject(obj, i), inner, `${path}/${i}`, depth + 1)
        return
      }
      if (type !== 3 /* FPDF_PAGEOBJ_IMAGE */ || !mod.FPDFPageObj_GetBounds(obj, rect, rect + 4, rect + 8, rect + 12)) return
      const [l, b, r, t] = [getF(rect), getF(rect + 4), getF(rect + 8), getF(rect + 12)]
      if (seeThrough(docPtr, pagePtr, obj, `${key}:${path}:${[l, b, r, t].join()}:${mod.FPDFImageObj_GetImageDataRaw(obj, 0, 0)}`)) return
      const [ma, mb, mc, md, me, mf] = toPage
      const corners = [
        [l, b],
        [r, b],
        [l, t],
        [r, t],
      ].map(([x, y]) => toDisplay(x * ma + y * mc + me, x * mb + y * md + mf))
      const xs = corners.map((c) => c[0])
      const ys = corners.map((c) => c[1])
      out.push([Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)])
    }
    const n = mod.FPDFPage_CountObjects(pagePtr)
    for (let i = 0; i < n; i++) visit(mod.FPDFPage_GetObject(pagePtr, i), [1, 0, 0, 1, 0, 0], String(i), 0)
    return out
  } finally {
    free(m)
    free(rect)
    free(point)
  }
}

// ── Layers (optional content)

/** How deep drawings inside drawings are followed. */
const MAX_NESTING = 16

/**
 * Calls `fn` with each picture on a page and inside its drawings (form XObjects), and the matrix
 * from the picture's surroundings to the page.
 */
function eachPicture(pagePtr: number, fn: (obj: number, toPage: Matrix) => void) {
  const m = scratch(24)
  const visit = (obj: number, toPage: Matrix, depth: number) => {
    const type = mod.FPDFPageObj_GetType(obj)
    if (type === 3 /* FPDF_PAGEOBJ_IMAGE */) return fn(obj, toPage)
    if (type !== 5 /* FPDF_PAGEOBJ_FORM */ || depth >= MAX_NESTING || !mod.FPDFPageObj_GetMatrix(obj, m)) return
    const inner = compose(toPage, [0, 4, 8, 12, 16, 20].map((o) => getF(m + o)) as Matrix)
    for (let i = 0, n = mod.FPDFFormObj_CountObjects(obj); i < n; i++) visit(mod.FPDFFormObj_GetObject(obj, i), inner, depth + 1)
  }
  try {
    for (let i = 0, n = mod.FPDFPage_CountObjects(pagePtr); i < n; i++) visit(mod.FPDFPage_GetObject(pagePtr, i), [1, 0, 0, 1, 0, 0], 0)
  } finally {
    free(m)
  }
}

/** The open file's bytes, which PDFium keeps in its memory. Good until PDFium runs again: the memory can move. */
function fileBytesNow(): Uint8Array | null {
  const { filePtr } = ctx() as DocCtx & { filePtr?: number }
  return filePtr ? heap().HEAPU8.subarray(filePtr, filePtr + fileLength) : null
}

const reader = (bytes: Uint8Array, password: string) => openReader(bytes, inflate, password)

/** The open document as PDFium saves it, without encryption, for reading and changing its objects. */
function savedCopy(): Uint8Array {
  const saved = saveDocument(ctx().docPtr)
  return doc?.isEncrypted ? decrypted(saved) : saved
}

/** Whether the open file has layers. `maybe`: it has packed objects, and nobody has looked in them yet (isLayered). */
let layered: OpenResult['layered'] = 'no'

async function isLayered(): Promise<boolean> {
  if (layered === 'maybe') {
    const file = fileBytesNow()
    const pdf = file && (await reader(file, openPassword).catch(() => null))
    layered = pdf && (await hasLayers(pdf)) ? 'yes' : 'no'
  }
  return layered === 'yes'
}

async function layers(): Promise<Layer[]> {
  const file = fileBytesNow()
  const pdf = file && (await reader(file, openPassword))
  if (!pdf) throw new Error('Couldn’t read the layers of this PDF.')
  return [...(await readLayers(pdf)), ...copies.joined(onPages).map(([id, layer]) => ({ id, ...layer }))]
}

/** Whether there's a layer to switch: the file's, or an inserted page's. */
const anyLayers = async () => (await isLayered()) || [...copies.added.keys()].some(onPages)

/** The layers of copied pages (layerCopies.ts), and which layers are on each such page, by its key. */
let copies = new LayerCopies()
const copiedLayers = new Map<number, Set<number>>()
/** Whether a page that's there has this layer. */
const onPages = (id: number) => [...copiedLayers].some(([key, ids]) => byKey.has(key) && ids.has(id))

/** The open document's objects as they are now. */
async function liveObjects(): Promise<(Objects & Source) | null> {
  const file = fileBytesNow()
  const pdf = file && (await openReader(file, inflate, openPassword, COPY_KEYS).catch(() => null))
  if (!pdf) return openReader(savedCopy(), inflate, '', COPY_KEYS)
  const added = changesSaved(pdf.b.length)
  // PDFium's memory can have moved meanwhile.
  pdf.use(fileBytesNow()!)
  return new LiveObjects(pdf, added, [...LAYER_KEYS, ...COPY_KEYS])
}

/** The layers on pages that are about to be copied or deleted, for `matchLayers`. Null when the document has none. `written`: the copy is made from what's written (layersOn). */
async function pageLayers(indices: number[], written = false): Promise<number[][] | null> {
  if (!(copies.any || (await isLayered()))) return null
  const pdf = await liveObjects()
  if (!pdf) return null
  const out: number[][] = []
  for (const i of indices) {
    pdf.another()
    out.push((await layersOn(pdf, mod.EPDFDoc_GetPageObjectNumberByIndex(ctx().docPtr, i), written)).layers)
  }
  return out
}

/** Finds which layers the layers of new pages are copies of: `sources` has those of the pages they were made from. */
async function matchLayers(indices: number[], sources: number[][] | null) {
  if (!sources?.some((ids) => ids.length)) return
  const pdf = await liveObjects()
  if (!pdf) return
  // Saving adds to the list, but the open document's stays as it is.
  copies.listed ??= new Set((await States.read(pdf))?.groups)
  for (const [i, index] of indices.entries()) {
    const key = info(doc!.pages[index]).key
    pdf.another()
    const copy = await layersOn(pdf, key)
    if (sources[i].length && copies.match(copy, sources[i])) copiedLayers.set(key, new Set(sources[i].map((id) => copies.original(id))))
  }
}

/**
 * The document pages are drawn from while layers are switched: the open one's bytes, read where
 * they are, with what changed since and the layers' states (LayeredFile). `changes` is what's
 * switched, as text, and `edits` how often the open document had changed. Pages used last stay
 * open, at most VIEW_PAGES.
 */
let view: { changes: string; edits: number; docPtr: number; states: States | null; pages: Map<number, number>; close(): void } | null = null
const VIEW_PAGES = 4
/** How often the open document has changed. */
let edits = 0

function closeView() {
  const old = view
  view = null
  if (!old) return
  for (const pagePtr of old.pages.values()) mod.FPDF_ClosePage(pagePtr)
  old.close()
}

/** What PDFium writes after the open file's own bytes, `length` of them, to save the changes since it was opened. */
function changesSaved(length: number): Uint8Array {
  const parts: Uint8Array[] = []
  let at = 0
  const { addFunction, removeFunction, setValue } = mod.pdfium
  const write = addFunction((_: number, data: number, size: number) => {
    const from = Math.max(0, length - at)
    if (from < size) parts.push(heap().HEAPU8.slice(data + from, data + size))
    at += size
    return 1
  }, 'iiii')
  // FPDF_FILEWRITE: a version and the function.
  const writer = scratch(8)
  setValue(writer, 1, 'i32')
  setValue(writer + 4, write, 'i32')
  try {
    if (!mod.FPDF_SaveAsCopy(ctx().docPtr, writer, 1 /* FPDF_INCREMENTAL */)) throw new Error('Couldn’t copy the changes')
  } finally {
    removeFunction(write)
    free(writer)
  }
  const out = new Uint8Array(Math.max(0, at - length))
  let to = 0
  for (const part of parts) {
    out.set(part, to)
    to += part.length
  }
  return out
}

/** Opens a document PDFium reads through `file`, from the open one's bytes. */
function openLayered(file: LayeredFile): { docPtr: number; close(): void } | null {
  const { filePtr } = ctx() as DocCtx & { filePtr?: number }
  if (!filePtr) return null
  const { addFunction, removeFunction, setValue } = mod.pdfium
  const read = addFunction((_: number, at: number, to: number, size: number) => (file.read(heap().HEAPU8, filePtr, at >>> 0, to, size) ? 1 : 0), 'iiiii')
  // FPDF_FILEACCESS: the length, the function and what it's given.
  const access = scratch(12)
  setValue(access, file.length, 'i32')
  setValue(access + 4, read, 'i32')
  setValue(access + 8, 0, 'i32')
  const docPtr = mod.FPDF_LoadCustomDocument(access, openPassword)
  const release = () => {
    removeFunction(read)
    free(access)
  }
  if (!docPtr || mod.FPDF_GetPageCount(docPtr) !== doc?.pageCount) {
    if (docPtr) mod.FPDF_CloseDocument(docPtr)
    release()
    return null
  }
  return {
    docPtr,
    close() {
      mod.FPDF_CloseDocument(docPtr)
      release()
    },
  }
}

/** The document to draw from with `changes`, made when there's none or it's out of date. */
async function switchedView(changes: Layers) {
  const key = JSON.stringify(changes)
  if (view?.changes === key && view.edits === edits) return view
  closeView()
  const bytes = fileBytesNow()
  const pdf = bytes && (await reader(bytes, openPassword).catch(() => null))
  // The open document's pages, with their pictures, aren't drawn from meanwhile: their memory is for the other's.
  ctx().pageCache.forceReleaseAll()
  // PDFium leaves out what's before the header.
  const make = (added: Uint8Array) => {
    pdf!.use(fileBytesNow()!)
    return LayeredFile.make(pdf!, added, all)
  }
  const open = pdf && (await States.read(pdf))
  // Only what's a layer in this document: its state is written over the object with that number.
  const known = new Set([...(open?.groups ?? []), ...copies.added.keys(), ...copies.of.keys()])
  let all: Layers = Object.fromEntries(Object.entries(changes).filter(([id]) => known.has(Number(id))))
  // Copies of layers show as the layers do.
  if (copies.any) all = await copies.states(all, async (id) => (await open?.layer(id)) ?? true)
  let added = pdf && edits ? changesSaved(pdf.b.length) : new Uint8Array()
  let file = pdf && (await make(added))
  // A file whose table is broken gets a whole one from PDFium, so that's asked for without edits too.
  if (pdf && !file && !edits) file = await make((added = changesSaved(pdf.b.length)))
  const states = pdf && (await States.read(copies.any ? new LiveObjects(pdf, added, LAYER_KEYS) : pdf, all, [...copies.added.keys()]))
  const opened = (file && openLayered(file)) ?? (await openStates(changes))
  view = { changes: key, edits, docPtr: opened.docPtr, states, pages: new Map(), close: opened.close }
  return view
}

/** For a file that can't be read here though PDFium opens it: a whole copy with the states in it. */
async function openStates(changes: Layers) {
  const copy = copies.place(savedCopy(), onPages)
  const pdf = await reader(copy, '')
  return openSource(pdf ? await keepLayers(copy, pdf, changes) : copy, '')
}

/** A page of that document, like acquirePage's. */
async function viewPage(changes: Layers, index: number) {
  const v = await switchedView(changes)
  let pagePtr = v.pages.get(index)
  if (pagePtr) v.pages.delete(index)
  else {
    pagePtr = mod.FPDF_LoadPage(v.docPtr, index)
    if (!pagePtr) throw new Error('Couldn’t show the page with those layers.')
    await hideMarks(pagePtr, v.states)
  }
  v.pages.set(index, pagePtr)
  for (const [oldest, ptr] of v.pages) {
    if (v.pages.size <= VIEW_PAGES) break
    v.pages.delete(oldest)
    mod.FPDF_ClosePage(ptr)
  }
  return { docPtr: v.docPtr, pagePtr, release() {} }
}

/** Hides the marks on a page of that document that a hidden layer has. */
async function hideMarks(pagePtr: number, states: States | null) {
  for (let i = mod.FPDFPage_GetAnnotCount(pagePtr) - 1; i >= 0; i--) {
    const annot = mod.FPDFPage_GetAnnot(pagePtr, i)
    if (!annot) continue
    const bytes = mod.FPDFAnnot_HasKey(annot, 'OC') ? fileBytesNow() : null
    if (bytes && (await states?.hides(mod.EPDFAnnot_GetObjectNumber(annot), bytes))) mod.FPDFAnnot_SetFlags(annot, mod.FPDFAnnot_GetFlags(annot) | PdfAnnotationFlags.HIDDEN)
    mod.FPDFPage_CloseAnnot(annot)
  }
}

/** Whether each page has marks with a layer of their own, by key, until the pages change. */
const layeredMarks = new Map<number, boolean>()

/** Such a page is drawn from that document also when no layer is switched, since PDFium shows the marks in the open one whatever their layer. */
function hasLayeredMarks(key: number, index: number): boolean {
  let known = layeredMarks.get(key)
  if (known === undefined) {
    known = false
    eachAnnot(index, (annot) => {
      if (mod.FPDFAnnot_HasKey(annot, 'OC')) known = true
    })
    layeredMarks.set(key, known)
  }
  return known
}

/** Every layer was switched back: a drawing asked for before then must not keep a document it had to make. */
let switchedBack = false

async function switchLayers(changes: Layers) {
  switchedBack = !Object.keys(changes).length
  if (switchedBack) closeView()
  else await switchedView(changes)
}

/** The document is open to be read as it looks (open's `shown`): what hidden layers hold is taken out of each page. */
let onlyShown = false

/** Takes the content of hidden layers out of a page, and out of the drawings on it (see hideLayers). */
function takeOutHidden(pagePtr: number) {
  const buf = scratch(72)
  const hidden = (obj: number) => {
    for (let i = mod.FPDFPageObj_CountMarks(obj) - 1; i >= 0; i--) {
      const mark = mod.FPDFPageObj_GetMark(obj, i)
      if (mark && mod.FPDFPageObjMark_GetName(mark, buf + 8, 64, buf) && mod.pdfium.UTF16ToString(buf + 8) === 'OC' && mod.FPDFPageObjMark_GetParamIntValue(mark, HIDDEN_KEY, buf + 4)) return true
    }
    return false
  }
  const visit = (count: number, at: (i: number) => number, remove: (obj: number) => boolean, depth: number) => {
    for (let i = count - 1; i >= 0; i--) {
      const obj = at(i)
      if (hidden(obj)) {
        if (remove(obj)) mod.FPDFPageObj_Destroy(obj)
      } else if (mod.FPDFPageObj_GetType(obj) === 5 /* FPDF_PAGEOBJ_FORM */ && depth < MAX_NESTING) {
        visit(mod.FPDFFormObj_CountObjects(obj), (k) => mod.FPDFFormObj_GetObject(obj, k), (o) => mod.FPDFFormObj_RemoveObject(obj, o), depth + 1)
      }
    }
  }
  try {
    visit(mod.FPDFPage_CountObjects(pagePtr), (i) => mod.FPDFPage_GetObject(pagePtr, i), (o) => mod.FPDFPage_RemoveObject(pagePtr, o), 0)
  } finally {
    free(buf)
  }
}

// ── Pictures too big to decode

/**
 * The most pixels a JPEG 2000 picture is decoded at. PDFium's decoder holds about 13 bytes a
 * pixel while it works, and its memory stops at 2 GB: a 12,608 × 16,806 picture (212 million
 * pixels) needs 2.6 GB at full size. PDFium decodes such a picture at a half, a quarter… of its
 * size when it's drawn that much smaller, so a page with one is drawn small enough for that.
 */
const JPX_MAX_PIXELS = 60_000_000

/** A picture's size when it's JPEG 2000, else null. */
function jpxSize(obj: number): { w: number; h: number } | null {
  const buf = scratch(16)
  try {
    if (!mod.FPDFImageObj_GetImagePixelSize(obj, buf, buf + 4)) return null
    const w = mod.pdfium.getValue(buf, 'i32') >>> 0
    const h = mod.pdfium.getValue(buf + 4, 'i32') >>> 0
    const filters = mod.FPDFImageObj_GetImageFilterCount(obj)
    return filters > 0 && mod.FPDFImageObj_GetImageFilter(obj, filters - 1, buf, 16) === 10 && mod.pdfium.UTF8ToString(buf) === 'JPXDecode' ? { w, h } : null
  } finally {
    free(buf)
  }
}

/** How many times a JPEG 2000 codestream can be halved: its number of decomposition levels, from its COD marker. */
function jpxLevels(obj: number): number {
  const size = mod.FPDFImageObj_GetImageDataRaw(obj, 0, 0)
  if (!size) return 0
  // The main header comes first, before any tile's data.
  const take = Math.min(size, 64 * 1024)
  const buf = scratch(size)
  try {
    mod.FPDFImageObj_GetImageDataRaw(obj, buf, size)
    const b = heap().HEAPU8.subarray(buf, buf + take)
    let i = 0
    while (i + 1 < b.length && !(b[i] === 0xff && b[i + 1] === 0x4f)) i++
    for (i += 2; i + 3 < b.length; ) {
      if (b[i] !== 0xff) return 0
      const marker = b[i + 1]
      if (marker === 0x90 || marker === 0x93) return 0
      if (marker === 0x52) return i + 9 < b.length ? b[i + 9] : 0
      i += 2 + ((b[i + 2] << 8) | b[i + 3])
    }
    return 0
  } finally {
    free(buf)
  }
}

/** How a page has to be drawn for the JPEG 2000 pictures on it (see fitPictures). */
interface PictureFit {
  /** The largest scale, or Infinity. */
  most: number
  /** The fewest pixels across the bitmap it's drawn in, or 0. */
  across: number
}

/**
 * PDFium decodes a JPEG 2000 picture at a half, a quarter… of its size by comparing it with the bitmap
 * it draws in, however small the picture is on the page: it skips
 * floor(log2(min(w / bitmap width, h / bitmap height))) levels. Up to scale `most`, each comes to
 * JPX_MAX_PIXELS or fewer. In a bitmap narrower than `across`, one would skip more levels than it has,
 * and PDFium leaves it out.
 */
function fitPictures(pagePtr: number, { width, height }: { width: number; height: number }): PictureFit {
  const fit = { most: Infinity, across: 0 }
  let widest = Infinity
  eachPicture(pagePtr, (obj) => {
    const size = jpxSize(obj)
    if (!size) return
    const { w, h } = size
    const levels = jpxLevels(obj)
    fit.across = Math.max(fit.across, Math.floor(w / 2 ** (levels + 1)) + 1)
    if (w * h <= JPX_MAX_PIXELS) return
    let skip = 0
    while (Math.ceil(w / 2 ** skip) * Math.ceil(h / 2 ** skip) > JPX_MAX_PIXELS) skip++
    skip = Math.min(skip, levels)
    // A little under, so PDFium's whole-pixel sizes still come to that many levels.
    fit.most = Math.min(fit.most, (Math.min(w / width, h / height) / 2 ** skip) * 0.97)
    widest = Math.min(widest, Math.floor(w / 2 ** skip))
  })
  fit.across = Math.min(fit.across, widest)
  return fit
}

/** fitPictures' answer for each page used so far, by key, until the pages change or turn. */
const fits = new Map<number, PictureFit>()
const FIT_PAGES = 4096

function pictureFit(key: number, pagePtr: number): PictureFit {
  let known = fits.get(key)
  if (known === undefined) {
    known = fitPictures(pagePtr, page(key).size)
    if (fits.size >= FIT_PAGES) fits.clear()
    fits.set(key, known)
  }
  return known
}

/** Maps a band's pixels for a dark page, except where `boxes` (device pixels, in the band) are. */
function darken(map: PixelMap, px: Uint8ClampedArray, width: number, rows: number, boxes: [number, number, number, number][]) {
  const stride = width * 4
  for (let y = 0; y < rows; y++) {
    const row = y * stride
    let x = 0
    // Pictures crossing this row, left to right.
    const spans = boxes.filter((b) => b[1] <= y + 0.5 && b[3] > y + 0.5).sort((a, b) => a[0] - b[0])
    for (const [left, , right] of spans) {
      const from = Math.max(x, Math.min(width, Math.floor(left)))
      if (from > x) map.apply(px, row + x * 4, row + from * 4)
      x = Math.max(x, Math.min(width, Math.ceil(right)))
    }
    if (x < width) map.apply(px, row + x * 4, row + stride)
  }
}

/** A page of the open document, for drawing. */
function ownPage(index: number) {
  const pc = ctx().acquirePage(index)
  return { docPtr: ctx().docPtr, pagePtr: pc.pagePtr, release: () => pc.release() }
}

async function render(key: number, scale: number, rect: Box | null, dark?: DarkPage | null, highlight?: Box | null, layerChanges?: Layers | null): Promise<Bitmap> {
  const p = page(key)
  const r = rect ?? { x: 0, y: 0, w: p.size.width, h: p.size.height }
  let width = Math.max(1, Math.round(r.w * scale))
  let height = Math.max(1, Math.round(r.h * scale))
  let sx = width / r.w
  let sy = height / r.h
  // A page that's one photo (a scan) is a picture: a dark page leaves it as it is.
  const changed = !!layerChanges && Object.keys(layerChanges).length > 0
  const switched = changed ? layerChanges : copiedLayers.has(key) || (layered !== 'no' && hasLayeredMarks(key, p.index) && (await isLayered())) ? {} : null
  const photo = switched ? null : await drawnPhoto(key, p, width, height, [sx, 0, 0, sy, -sx * r.x, -sy * r.y])
  if (photo) return { width, height, photo: true, bands: [{ y: 0, height, image: photo.transferToImageBitmap() }] }
  const pc = switched ? await viewPage(switched, p.index) : ownPage(p.index)
  // A picture too big to decode at this size: the page is drawn smaller, and its bands share one
  // decoding of it (PDFium's limited image cache would decode it again for each). For part of a
  // page (a tile), PDFium decodes only that part.
  const { most, across } = pictureFit(key, pc.pagePtr)
  let flags = 0x01 | 0x10 | 0x200
  if (!rect && scale > most) {
    width = Math.max(1, Math.round(r.w * most))
    height = Math.max(1, Math.round(r.h * most))
    sx = width / r.w
    sy = height / r.h
    highlight = null
    flags = 0x01 | 0x10
  }
  // For a picture that can't be decoded that small, the bitmap has room beside the page.
  const wide = Math.max(width, across)
  if (wide > width) flags = 0x01 | 0x10
  const bandRows = Math.max(1, Math.min(height, Math.floor(BAND_PIXELS / wide)))
  const stride = wide * 4
  const buffer = scratch(stride * bandRows)
  const matrix = scratch(24)
  const clip = scratch(16)
  const bands: Band[] = []
  // Filled-in form values are drawn by the form layer, not the page's annotations.
  const form = hasForms ? openForm(pc.pagePtr, pc.docPtr) : null
  const map = dark ? pixelMap(dark) : null
  try {
    // The pictures, in device pixels of the whole rendering.
    const pictures = map ? pictureBoxes(pc.pagePtr, p, key, pc.docPtr).map(([l, t, rt, b]) => [sx * (l - r.x), sy * (t - r.y), sx * (rt - r.x), sy * (b - r.y)] as [number, number, number, number]) : []
    for (let y = 0; y < height; y += bandRows) {
      const rows = Math.min(bandRows, height - y)
      // A new highlight only changes the bands crossing its quads. Keep the original
      // band boundaries and matrix so text at the edges rasterizes exactly as before.
      if (highlight && !form && !rect && !dark) {
        const top = Math.floor(highlight.y * sy) - 2
        const bottom = Math.ceil((highlight.y + highlight.h) * sy) + 2
        if (y + rows <= top || y >= bottom) continue
      }
      const bitmap = mod.FPDFBitmap_CreateEx(wide, rows, 4 /* BGRA */, buffer, stride)
      try {
        mod.FPDFBitmap_FillRect(bitmap, 0, 0, wide, rows, 0xffffffff)
        // Display points → device pixels. PDFium applies the page's own rotation first.
        new Float32Array(heap().HEAPF32.buffer, matrix, 6).set([sx, 0, 0, sy, -sx * r.x, -sy * r.y - y])
        new Float32Array(heap().HEAPF32.buffer, clip, 4).set([0, 0, width, rows])
        // FPDF_ANNOT | FPDF_REVERSE_BYTE_ORDER (RGBA, as canvases want it) | FPDF_RENDER_LIMITEDIMAGECACHE
        mod.FPDF_RenderPageBitmapWithMatrix(bitmap, pc.pagePtr, matrix, clip, flags)
        if (form) mod.FPDF_FFLDraw(form.handle, bitmap, pc.pagePtr, Math.round(-sx * r.x), Math.round(-sy * r.y - y), Math.round(p.size.width * sx), Math.round(p.size.height * sy), 0, 0x01 | 0x10)
      } finally {
        mod.FPDFBitmap_Destroy(bitmap)
      }
      if (wide > width) for (let row = 1; row < rows; row++) heap().HEAPU8.copyWithin(buffer + row * width * 4, buffer + row * stride, buffer + row * stride + width * 4)
      const view = new Uint8ClampedArray(heap().HEAPU8.buffer, buffer, width * 4 * rows)
      if (map) darken(map, view, width, rows, pictures.flatMap(([l, t, rt, b]) => (b > y && t < y + rows ? [[l, t - y, rt, b - y] as [number, number, number, number]] : [])))
      let image: ImageBitmap | undefined
      if (canMakeBitmaps) image = await createImageBitmap(new ImageData(view, width, rows)).catch(() => undefined)
      bands.push(image ? { y, height: rows, image } : { y, height: rows, data: view.slice().buffer })
    }
    if (watchBlanks && !blankChecked.has(key)) blankTodo.add(key)
    return { width, height, bands }
  } finally {
    form?.close()
    free(buffer)
    free(matrix)
    free(clip)
    pc.release()
    if (changed && switchedBack) closeView()
  }
}

/** Render directly to 8-bit grayscale in the worker so OCR avoids main-thread canvas readback. */
async function renderGrayscale(key: number, scale: number, rect: Box | null): Promise<GrayBitmap> {
  const p = page(key)
  const r = rect ?? { x: 0, y: 0, w: p.size.width, h: p.size.height }
  let width = Math.max(1, Math.round(r.w * scale))
  let height = Math.max(1, Math.round(r.h * scale))
  let sx = width / r.w
  let sy = height / r.h
  const photo = await drawnPhoto(key, p, width, height, [sx, 0, 0, sy, -sx * r.x, -sy * r.y])
  if (photo) {
    const rgba = photo.getContext('2d')!.getImageData(0, 0, width, height).data
    photo.width = photo.height = 0
    const gray = new Uint8Array(width * height)
    for (let i = 0, src = 0; i < gray.length; i++, src += 4) gray[i] = (77 * rgba[src] + 150 * rgba[src + 1] + 29 * rgba[src + 2] + 128) >> 8
    return { width, height, data: gray.buffer }
  }
  const pc = ctx().acquirePage(p.index)
  // Smaller when a picture on the page is too big to decode at this size, as in render.
  const { most, across } = pictureFit(key, pc.pagePtr)
  let flags = 0x01 | 0x10 | 0x200
  if (!rect && scale > most) {
    width = Math.max(1, Math.round(r.w * most))
    height = Math.max(1, Math.round(r.h * most))
    sx = width / r.w
    sy = height / r.h
    flags = 0x01 | 0x10
  }
  const wide = Math.max(width, across)
  if (wide > width) flags = 0x01 | 0x10
  const bandRows = Math.max(1, Math.min(height, Math.floor(BAND_PIXELS / wide)))
  const stride = wide * 4
  const buffer = scratch(stride * bandRows)
  const matrix = scratch(24)
  const clip = scratch(16)
  const gray = new Uint8Array(width * height)
  const form = hasForms ? openForm(pc.pagePtr) : null
  try {
    for (let y = 0; y < height; y += bandRows) {
      const rows = Math.min(bandRows, height - y)
      const bitmap = mod.FPDFBitmap_CreateEx(wide, rows, 4 /* BGRA */, buffer, stride)
      try {
        mod.FPDFBitmap_FillRect(bitmap, 0, 0, wide, rows, 0xffffffff)
        new Float32Array(heap().HEAPF32.buffer, matrix, 6).set([sx, 0, 0, sy, -sx * r.x, -sy * r.y - y])
        new Float32Array(heap().HEAPF32.buffer, clip, 4).set([0, 0, width, rows])
        mod.FPDF_RenderPageBitmapWithMatrix(bitmap, pc.pagePtr, matrix, clip, flags)
        if (form) mod.FPDF_FFLDraw(form.handle, bitmap, pc.pagePtr, Math.round(-sx * r.x), Math.round(-sy * r.y - y), Math.round(p.size.width * sx), Math.round(p.size.height * sy), 0, 0x01 | 0x10)
      } finally {
        mod.FPDFBitmap_Destroy(bitmap)
      }
      const rgba = heap().HEAPU8
      let dst = y * width
      for (let row = 0; row < rows; row++) {
        let src = buffer + row * stride
        for (let x = 0; x < width; x++, src += 4) gray[dst++] = (77 * rgba[src] + 150 * rgba[src + 1] + 29 * rgba[src + 2] + 128) >> 8
      }
    }
    return { width, height, data: gray.buffer }
  } finally {
    form?.close()
    free(buffer)
    free(matrix)
    free(clip)
    pc.release()
  }
}

// ── Text

/**
 * Every character's code, box and direction, in PDFium's order, for the selection (text/model.ts
 * puts them in reading order). Boxes are the loose ones: a line's characters share its height.
 */
function glyphs(key: number): PageGlyphs {
  const p = page(key)
  const pc = ctx().acquirePage(p.index)
  const rect = scratch(16)
  const matrix = scratch(24)
  try {
    const tp = pc.getTextPage()
    const count = Math.max(0, mod.FPDFText_CountChars(tp))
    const codes = new Uint32Array(count)
    const boxes = new Float32Array(count * 4).fill(NaN)
    const flags = new Uint8Array(count)
    // Page space to display points: x' = ox + x·ax + y·bx, y' = oy + x·ay + y·by.
    const o = internals.convertPagePointToDevicePoint(doc!, p, { x: 0, y: 0 })
    const ex = internals.convertPagePointToDevicePoint(doc!, p, { x: 1, y: 0 })
    const ey = internals.convertPagePointToDevicePoint(doc!, p, { x: 0, y: 1 })
    const [ax, ay, bx, by] = [ex.x - o.x, ex.y - o.y, ey.x - o.x, ey.y - o.y]
    for (let i = 0; i < count; i++) {
      const code = mod.FPDFText_GetUnicode(tp, i)
      codes[i] = code
      let f = mod.FPDFText_IsGenerated(tp, i) === 1 ? GLYPH_ADDED : 0
      if (code === 2 || mod.FPDFText_IsHyphen(tp, i) === 1) f |= GLYPH_HYPHEN
      if (code === 13 || code === 10 || (f & GLYPH_ADDED && code === 32)) {
        flags[i] = f
        continue
      }
      if (mod.FPDFText_GetLooseCharBox(tp, i, rect)) {
        const [l, t, r, b] = [getF(rect), getF(rect + 4), getF(rect + 8), getF(rect + 12)]
        if (r > l && t > b) {
          const xs = [l * ax + t * bx, r * ax + t * bx, l * ax + b * bx, r * ax + b * bx]
          const ys = [l * ay + t * by, r * ay + t * by, l * ay + b * by, r * ay + b * by]
          const x0 = Math.min(...xs)
          const y0 = Math.min(...ys)
          boxes[i * 4] = o.x + x0
          boxes[i * 4 + 1] = o.y + y0
          boxes[i * 4 + 2] = Math.max(...xs) - x0
          boxes[i * 4 + 3] = Math.max(...ys) - y0
        }
      }
      // The way the text runs on screen, from the character's matrix, in quarter turns.
      if (mod.FPDFText_GetMatrix(tp, i, matrix)) {
        const [ma, mb] = [getF(matrix), getF(matrix + 4)]
        const dx = ma * ax + mb * bx
        const dy = ma * ay + mb * by
        f |= Math.abs(dx) >= Math.abs(dy) ? (dx >= 0 ? 0 : 2) : dy >= 0 ? 1 : 3
      }
      flags[i] = f
    }
    return withPageObjects(pc.pagePtr, tp, { codes, boxes, flags }, [o.x, o.y, ax, ay, bx, by])
  } finally {
    free(rect)
    free(matrix)
    pc.release()
  }
}

/** A PDF text string's bytes: UTF-16 or UTF-8 after a byte order mark, else one byte a character. */
function pdfString(b: Uint8Array): string {
  if (b[0] === 0xfe && b[1] === 0xff) return new TextDecoder('utf-16be').decode(b.subarray(2))
  if (b[0] === 0xef && b[1] === 0xbb && b[2] === 0xbf) return new TextDecoder().decode(b.subarray(3))
  return String.fromCharCode(...b)
}

const RTL_CODE = (c: number) => (c >= 0x590 && c <= 0x8ff) || (c >= 0xfb1d && c <= 0xfdff) || (c >= 0xfe70 && c <= 0xfeff)

/**
 * What PDFium's character list leaves out, from the page's text objects. On a page with
 * right-to-left text, each character's object in the order the page draws them: a mixed line's
 * runs are read in that order, which PDFium's list doesn't keep. And characters beyond U+FFFF
 * (an emoji, a rare Chinese character) given as /ActualText, which PDFium drops: they're added
 * after PDFium's characters, spread over their object, and the object's own characters go.
 */
function withPageObjects(pagePtr: number, tp: number, g: PageGlyphs, [ox, oy, ax, ay, bx, by]: number[]): PageGlyphs {
  const count = g.codes.length
  const rtl = g.codes.some(RTL_CODE)
  const objects = mod.FPDFPage_CountObjects(pagePtr)
  const index = new Map<number, number>()
  /** Each /ActualText span by its mark, which the text objects inside one span share, and what it covers. */
  const spans = new Map<number, { objs: number[]; text: string }>()
  const len = scratch(4)
  try {
    for (let i = 0; i < objects; i++) {
      const obj = mod.FPDFPage_GetObject(pagePtr, i)
      if (mod.FPDFPageObj_GetType(obj) !== 1 /* text */) continue
      index.set(obj, i)
      const marks = mod.FPDFPageObj_CountMarks(obj)
      for (let m = 0; m < marks; m++) {
        const mark = mod.FPDFPageObj_GetMark(obj, m)
        // The raw bytes: PDFium's string form of them reads UTF-16 as UTF-8 and loses some.
        if (!mark || !mod.FPDFPageObjMark_GetParamBlobValue(mark, 'ActualText', 0, 0, len)) continue
        const known = spans.get(mark)
        if (known) {
          known.objs.push(obj)
          continue
        }
        const bytes = mod.pdfium.getValue(len, 'i32')
        if (bytes < 2) continue
        const buf = scratch(bytes)
        mod.FPDFPageObjMark_GetParamBlobValue(mark, 'ActualText', buf, bytes, len)
        const text = pdfString(heap().HEAPU8.slice(buf, buf + bytes))
        free(buf)
        spans.set(mark, { objs: [obj], text })
      }
    }
    const extra = [...spans.values()].filter((span) => /[\u{10000}-\u{10ffff}]/u.test(span.text))
    if (!rtl && !extra.length) return g
    const replaced = new Set(extra.flatMap((e) => e.objs))
    const order = new Int32Array(count).fill(-1)
    for (let i = 0; i < count; i++) {
      const obj = mod.FPDFText_GetTextObject(tp, i)
      order[i] = index.get(obj) ?? -1
      // The object's own characters stand for what /ActualText gives instead.
      if (replaced.has(obj)) {
        g.codes[i] = 0xfffe
        g.boxes.fill(NaN, i * 4, i * 4 + 4)
      }
    }
    if (!extra.length) return { ...g, order }
    const codes: number[] = []
    const boxes: number[] = []
    const flags: number[] = []
    const orders: number[] = []
    const bounds = scratch(16)
    try {
      for (const { objs, text } of extra) {
        // The span's text goes once, over the objects it covers on the line of its first one, as
        // the page shows them.
        const xs: number[] = []
        const ys: number[] = []
        let line: [number, number] | null = null
        for (const one of objs) {
          if (!mod.FPDFPageObj_GetBounds(one, bounds, bounds + 4, bounds + 8, bounds + 12)) continue
          const [l, b, r, t] = [getF(bounds), getF(bounds + 4), getF(bounds + 8), getF(bounds + 12)]
          const cx = [l * ax + t * bx, r * ax + t * bx, l * ax + b * bx, r * ax + b * bx]
          const cy = [l * ay + t * by, r * ay + t * by, l * ay + b * by, r * ay + b * by]
          const [top, bottom] = [Math.min(...cy), Math.max(...cy)]
          if (line && (top >= line[1] || bottom <= line[0])) continue
          line ??= [top, bottom]
          xs.push(...cx)
          ys.push(...cy)
        }
        if (!xs.length) continue
        const place = Math.min(...objs.map((o) => index.get(o) ?? Infinity))
        const x0 = ox + Math.min(...xs)
        const y0 = oy + Math.min(...ys)
        const w = Math.max(...xs) - Math.min(...xs)
        const h = Math.max(...ys) - Math.min(...ys)
        const chars = [...text]
        const shown = chars.filter((c) => c.trim()).length || 1
        let k = 0
        for (const c of chars) {
          const code = c.codePointAt(0)!
          codes.push(code)
          orders.push(Number.isFinite(place) ? place : -1)
          if (!c.trim()) {
            boxes.push(NaN, NaN, NaN, NaN)
            flags.push(GLYPH_ADDED)
            continue
          }
          boxes.push(x0 + (w * k) / shown, y0, w / shown, h)
          flags.push(0)
          k++
        }
      }
    } finally {
      free(bounds)
    }
    const join = <T extends Uint32Array | Float32Array | Uint8Array | Int32Array>(a: T, more: number[], make: (n: number) => T) => {
      const out = make(a.length + more.length)
      out.set(a)
      out.set(more, a.length)
      return out
    }
    return {
      codes: join(g.codes, codes, (n) => new Uint32Array(n)),
      boxes: join(g.boxes, boxes, (n) => new Float32Array(n)),
      flags: join(g.flags, flags, (n) => new Uint8Array(n)),
      order: join(order, orders, (n) => new Int32Array(n)),
    }
  } finally {
    free(len)
  }
}

/** Whether a character shows as something, rather than a space or a control character. */
const isMark = (code: number) => code > 0x20 && code !== 0xfeff && code !== 0xfffe && code !== 0xfffd && !(code >= 0x7f && code < 0xa0)

function statsForIndex(index: number, searchKey?: number, checkLayout = false): PageTextStats {
  const pc = ctx().acquirePage(index)
  try {
    const tp = pc.getTextPage()
    const count = mod.FPDFText_CountChars(tp)
    let nonWhitespaceCount = 0
    for (let i = 0; i < count; i++) {
      if (isMark(mod.FPDFText_GetUnicode(tp, i))) {
        nonWhitespaceCount++
        if (nonWhitespaceCount >= 1500) break
      }
    }
    // A page full of text isn't a scan to read (if it is one, it already has its text).
    const imageCoverage = nonWhitespaceCount < 1500 ? pictureCoverage(pc.pagePtr) : 0
    // Scans often carry a little real text (a page number, a "downloaded from" line): measure how
    // much of the page it takes up, which only matters on a page that is mostly a picture.
    const textCoverage = imageCoverage >= 0.3 && nonWhitespaceCount >= 10 ? textArea(tp, count, pc.pagePtr) : 0
    if (searchKey !== undefined) rememberForSearch(searchKey, pc, tp, count)
    const stats: PageTextStats = { index, charCount: count, nonWhitespaceCount, imageCoverage, textCoverage }
    if (imageCoverage >= 0.3 && hasTextLayer(tp, count)) stats.textLayer = true
    if (checkLayout) checkWordLayout(pc.pagePtr, stats)
    // While the page is open: what the Attached files section lists.
    const files = markedFiles(info(doc!.pages[index]).key, pc.pagePtr)
    if (files.length) stats.files = files
    return stats
  } finally {
    pc.release()
  }
}

/** Whether the page has the invisible text put over a scan once it's been read, however few words that is. */
function hasTextLayer(tp: number, count: number): boolean {
  for (let i = 0; i < count; i++) {
    if (!isMark(mod.FPDFText_GetUnicode(tp, i))) continue
    const object = mod.FPDFText_GetTextObject(tp, i)
    if (object && mod.FPDFTextObj_GetTextRenderMode(object) === 3 /* invisible */) return true
  }
  return false
}

/** Share of the page (0–1) covered by the boxes of its characters. */
function textArea(tp: number, count: number, pagePtr: number): number {
  const width = mod.FPDF_GetPageWidthF(pagePtr)
  const height = mod.FPDF_GetPageHeightF(pagePtr)
  if (!(width > 0 && height > 0)) return 0
  const box = scratch(32)
  let area = 0
  try {
    for (let i = 0; i < count; i++) {
      if (!mod.FPDFText_GetCharBox(tp, i, box, box + 8, box + 16, box + 24)) continue
      const w = getD(box + 8) - getD(box)
      const h = getD(box + 24) - getD(box + 16)
      if (w > 0 && h > 0) area += w * h
    }
  } finally {
    free(box)
  }
  return Math.min(1, area / (width * height))
}

/**
 * Share of the page (0–1) under pictures, adding them up, as scanners may draw a page in strips.
 * Objects inside a form XObject report bounds in the form's own space, so they're carried to the
 * page through each form's matrix.
 */
function pictureCoverage(pagePtr: number): number {
  const page = scratch(24)
  const rect = scratch(16)
  try {
    // The visible page, in the same space as the page's objects (its origin needn't be 0, 0).
    if (!mod.FPDF_GetPageBoundingBox(pagePtr, page)) return 0
    const [a, b, c, d] = [getF(page), getF(page + 4), getF(page + 8), getF(page + 12)]
    const [x0, x1, y0, y1] = [Math.min(a, c), Math.max(a, c), Math.min(b, d), Math.max(b, d)]
    const area = (x1 - x0) * (y1 - y0)
    if (!(area > 0)) return 0
    let covered = 0
    const visit = (obj: number, toPage: Matrix, depth: number) => {
      const type = mod.FPDFPageObj_GetType(obj)
      if (type === 5 /* FPDF_PAGEOBJ_FORM */ && depth < 4) {
        if (!mod.FPDFPageObj_GetMatrix(obj, page)) return
        const form: Matrix = [0, 4, 8, 12, 16, 20].map((o) => getF(page + o)) as Matrix
        const inner = compose(toPage, form)
        const n = mod.FPDFFormObj_CountObjects(obj)
        for (let i = 0; i < n && covered < 0.5; i++) visit(mod.FPDFFormObj_GetObject(obj, i), inner, depth + 1)
        return
      }
      // left, bottom, right, top
      if (type !== 3 /* FPDF_PAGEOBJ_IMAGE */ || !mod.FPDFPageObj_GetBounds(obj, rect, rect + 4, rect + 8, rect + 12)) return
      const [l, bt, r, t] = [getF(rect), getF(rect + 4), getF(rect + 8), getF(rect + 12)]
      const [ma, mb, mc, md, me, mf] = toPage
      const xs = [l * ma + bt * mc + me, r * ma + bt * mc + me, l * ma + t * mc + me, r * ma + t * mc + me]
      const ys = [l * mb + bt * md + mf, r * mb + bt * md + mf, l * mb + t * md + mf, r * mb + t * md + mf]
      const w = Math.min(Math.max(...xs), x1) - Math.max(Math.min(...xs), x0)
      const h = Math.min(Math.max(...ys), y1) - Math.max(Math.min(...ys), y0)
      if (w > 0 && h > 0) covered += (w * h) / area
    }
    const n = mod.FPDFPage_CountObjects(pagePtr)
    for (let i = 0; i < n && covered < 0.5; i++) visit(mod.FPDFPage_GetObject(pagePtr, i), [1, 0, 0, 1, 0, 0], 0)
    return Math.min(1, covered)
  } finally {
    free(page)
    free(rect)
  }
}

function pageTextStats(key: number): PageTextStats {
  return statsForIndex(page(key).index)
}

/**
 * How long one batch of background work (search, page statistics) may keep the worker before it
 * stops and answers for the pages done, so drawing a page that just came into view waits for at
 * most this long.
 */
const BATCH_BUDGET_MS = 30

/** Statistics for the first of `keys`, and for as many after it as fit in BATCH_BUDGET_MS. */
function pageTextStatsBatch(keys: number[]): PageTextStats[] {
  const started = performance.now()
  const out: PageTextStats[] = []
  for (const key of keys) {
    if (out.length && performance.now() - started > BATCH_BUDGET_MS) break
    out.push(statsForIndex(page(key).index, key))
  }
  return out
}

function documentTextStats(checkLayout = false): PageTextStats[] {
  const count = doc?.pages.length ?? 0
  const stats: PageTextStats[] = []
  for (let i = 0; i < count; i++) {
    stats.push(statsForIndex(i, undefined, checkLayout))
  }
  return stats
}

// ── Layout, for converting a page to Word

const RTL_CHAR = /[֐-ࣿיִ-﷿ﹰ-﻿]/
const LTR_CHAR = /[A-Za-z0-9À-ɏͰ-ϿЀ-ӿ]/
/** PDF's 14 standard fonts and common PostScript names, as the fonts Word documents use. */
const KNOWN_FONTS: Record<string, string> = {
  helvetica: 'Arial',
  arial: 'Arial',
  arialnarrow: 'Arial Narrow',
  times: 'Times New Roman',
  timesroman: 'Times New Roman',
  timesnewroman: 'Times New Roman',
  courier: 'Courier New',
  couriernew: 'Courier New',
  symbol: 'Symbol',
  zapfdingbats: 'Wingdings',
  // The metric-compatible stand-ins Linux (and Writan's own PDFs) use for Office's fonts.
  carlito: 'Calibri',
  caladea: 'Cambria',
  liberationsans: 'Arial',
  liberationsansnarrow: 'Arial Narrow',
  writansansnarrow: 'Arial Narrow',
  liberationserif: 'Times New Roman',
  liberationmono: 'Courier New',
  arimo: 'Arial',
  tinos: 'Times New Roman',
  cousine: 'Courier New',
  // Copies of Helvetica, Times and Courier that TeX and Ghostscript embed.
  nimbussans: 'Arial',
  nimbussansl: 'Arial',
  nimbussanl: 'Arial',
  nimbusroman: 'Times New Roman',
  nimbusromno9l: 'Times New Roman',
  nimbusmono: 'Courier New',
  nimbusmonol: 'Courier New',
  nimbusmonl: 'Courier New',
  texgyreheros: 'Arial',
  texgyretermes: 'Times New Roman',
  texgyrecursor: 'Courier New',
  texgyrepagella: 'Cambria',
  texgyreadventor: 'Arial',
  urwpalladio: 'Cambria',
  urwpalladiol: 'Cambria',
  urwgothic: 'Arial',
  urwgothicl: 'Arial',
  cmr: 'Times New Roman',
  cmbx: 'Times New Roman',
  cmti: 'Times New Roman',
  cmss: 'Arial',
  cmtt: 'Courier New',
  lmroman: 'Times New Roman',
  lmsans: 'Arial',
  lmmono: 'Courier New',
}

// TeX symbol fonts can return plausible but unrelated letters for operators.
// Check the PDF name before it is replaced with the font's family or a substitute.
function mathFont(base: string): boolean {
  return /^(?:MT2(?:MI|SY|EX)|CM(?:MI|SY|EX|BSY|BMI|MIB)\d|MS[AB]M\d|EU(?:FM|RM|SY|EX)\d|LMMath|HFBR(?:MI|SY)|rtxmi|rpxmi|[tp]x(?:mi|sy|ex)|New[TP]XMI|StandardSym|.*Math(?:-|$|Italic|Symbol|Extension))/i.test(base.replace(/^([A-Z]{6}\+)+/, ''))
}

// What TeX's font of large signs (CMEX) has at each code from 0. Its names say nothing to PDFium, so a sum reads as `X`.
const LARGE_SIGNS = [
  ...'()[]⌊⌋⌈⌉{}⟨⟩|‖/\\()()[]⌊⌋⌈⌉{}⟨⟩/\\()[]⌊⌋⌈⌉{}⟨⟩/\\/\\⎛⎞⎡⎤⎣⎦⎢⎥⎧⎫⎩⎭⎨⎬⎪⏐⎝⎠⎜⎟⟨⟩⨆⨆∮∮⨀⨀⨁⨁⨂⨂∑∏∫⋃⋂⨄⋀⋁∑∏∫⋃⋂⨄⋀⋁∐∐ˆˆˆ˜˜˜[]⌊⌋⌈⌉{}√√√√√',
  // Parts of roots, arrows and braces that lie on their side.
  ...'          ',
]
/** And what fonts with names for the parts of tall brackets have them as, from U+F8E6. */
const TALL_PARTS = '⏐⎯®©™⎛⎜⎝⎡⎢⎣⎧⎨⎩⎪⎮⎞⎟⎠⎤⎥⎦⎫⎬⎭'

/** Whether the page has text in a math font. */
function checkWordLayout(pagePtr: number, stats: PageTextStats) {
  const seen = new Set<number>()
  const visit = (obj: number, depth: number) => {
    const type = mod.FPDFPageObj_GetType(obj)
    if (type === 5 && depth < 4) {
      const n = mod.FPDFFormObj_CountObjects(obj)
      for (let i = 0; i < n && !stats.math; i++) visit(mod.FPDFFormObj_GetObject(obj, i), depth + 1)
    }
    if (type !== 1) return
    const font = mod.FPDFTextObj_GetFont(obj)
    if (!font || seen.has(font)) return
    seen.add(font)
    if (mathFont(fontName((buf, len) => mod.FPDFFont_GetBaseFontName(font, buf, len)))) stats.math = true
  }
  const n = mod.FPDFPage_CountObjects(pagePtr)
  for (let i = 0; i < n && !stats.math; i++) visit(mod.FPDFPage_GetObject(pagePtr, i), 0)
}

interface FontStyle {
  math?: boolean
  /** The font's own name, without its subset's. */
  name?: string
  font?: string
  bold: boolean
  italic: boolean
  invisible: boolean
  /** The kind of letters, as the PDF describes them: the Word writer picks a stand-in by it. */
  serif?: boolean
  mono?: boolean
}

const CONDENSED = /Condensed|Compressed|Narrow|(?:Cond|Cn)(?![a-z])/

/** A family name from a PDF font's name: `ABCDEF+TimesNewRomanPS-BoldMT` is Times New Roman. */
function cleanFontName(raw: string): string | undefined {
  let name = raw.replace(/^([A-Z]{6}\+)+/, '').trim()
  // Some subsets name only their weight.
  if (!name || /^(foxit|chrome)/i.test(name) || /^(regular|roman|book|medium|semi ?bold|demi|bold|heavy|black|light|italic|oblique|\s)+$/i.test(name)) return undefined
  name = name.split(/[,-]/)[0].trim()
  const compact = name.replace(/\s+/g, '').toLowerCase().replace(/(psmt|ps|mt)$/, '')
  if (KNOWN_FONTS[compact]) return KNOWN_FONTS[compact]
  name = name.replace(/(PSMT|PS|MT)$/, '')
  if (!/\s/.test(name)) {
    const styleless = name.replace(/(Bold|Italic|Oblique|Regular|Medium|Light|Semibold|SemiBold|Black|Heavy|Book|Condensed)+$/, '')
    if (styleless.length >= 2) name = styleless
    if (KNOWN_FONTS[name.toLowerCase()]) return KNOWN_FONTS[name.toLowerCase()]
    name = name.replace(/([a-z])([A-Z])/g, '$1 $2')
  } else {
    name = name.replace(/\s+(Bold|Italic|Oblique|Regular|Medium|Light|Semibold|Black|Heavy)(\s+\w+)*$/i, '')
  }
  return name.trim() || undefined
}

function fontName(read: (buf: number, len: number) => number): string {
  let len = 256
  for (let attempt = 0; attempt < 2; attempt++) {
    const buf = scratch(len)
    try {
      const n = read(buf, len)
      if (n <= 1) return ''
      if (n > len) {
        len = n
        continue
      }
      return new TextDecoder().decode(heap().HEAPU8.slice(buf, buf + n - 1))
    } finally {
      free(buf)
    }
  }
  return ''
}

/** Whether letters filled and outlined are outlined enough to look bold. Some PDFs outline all text by a hair. */
function thickOutline(obj: number): boolean {
  const ptr = scratch(4)
  try {
    const width = mod.FPDFPageObj_GetStrokeWidth(obj, ptr) ? mod.pdfium.getValue(ptr, 'float') : 0
    const size = mod.FPDFTextObj_GetFontSize(obj, ptr) ? mod.pdfium.getValue(ptr, 'float') : 0
    return !(size > 0) || width >= size * 0.015
  } finally {
    free(ptr)
  }
}

function textStyle(obj: number): FontStyle {
  const mode = obj ? mod.FPDFTextObj_GetTextRenderMode(obj) : 0
  const invisible = mode === 3 || mode === 7
  const font = obj ? mod.FPDFTextObj_GetFont(obj) : 0
  if (!font) return { bold: false, italic: false, invisible }
  const base = fontName((buf, len) => mod.FPDFFont_GetBaseFontName(font, buf, len))
  // An embedded font names its family; a missing one is drawn with PDFium's own stand-ins.
  const family = mod.FPDFFont_GetIsEmbedded(font) ? fontName((buf, len) => mod.FPDFFont_GetFamilyName(font, buf, len)) : ''
  const weight = mod.FPDFFont_GetWeight(font)
  const flags = mod.FPDFFont_GetFlags(font)
  const anglePtr = scratch(4)
  const angle = mod.FPDFFont_GetItalicAngle(font, anglePtr) ? mod.pdfium.getValue(anglePtr, 'i32') : 0
  free(anglePtr)
  const tex = base.replace(/^[A-Z]{6}\+/, '').match(/^(cmr|cmbx|cmti|cmss|cmtt)\d+$/i)?.[1].toLowerCase()
  const known = (tex && KNOWN_FONTS[tex]) || cleanFontName(base)
  // (Some programs write the tag of a font's subset into its family too: `Fcsnfp AdvTT86d47313`.)
  const own = known && Object.values(KNOWN_FONTS).includes(known)
  const inner = cleanFontName(family)
  let name = own || (known && inner?.replace(/ /g, '').endsWith(known.replace(/ /g, ''))) ? known : (inner ?? known)
  // Narrow letters are a font of their own: with the family's others, neither would get the right stand-in.
  if (name && CONDENSED.test(base) && !CONDENSED.test(name)) name = name === 'Arial' ? 'Arial Narrow' : `${name} Condensed`
  return {
    name: base.replace(/^([A-Z]{6}\+)+/, ''),
    math: mathFont(base),
    font: name,
    // Fill-and-stroke thickens the letters: how PDFs fake bold.
    bold: tex === 'cmbx' || (weight >= 600 && !PLAIN_NAME.test(base) && !(known && Object.values(KNOWN_FONTS).includes(known))) || BOLD_NAME.test(base) || BOLD_NAME.test(family) || (flags & (1 << 18)) !== 0 || (mode === 2 && thickOutline(obj)),
    italic: tex === 'cmti' || ITALIC_NAME.test(base) || ITALIC_NAME.test(family) || (flags & 64) !== 0 || angle !== 0,
    invisible,
    // (Left out when it isn't, as every piece of text on the page carries them.)
    serif: (flags & 2) !== 0 || undefined,
    mono: (flags & 1) !== 0 || undefined,
  }
}

/** Page-space bounds (left, bottom, right, top) as a box in display points. */
function displayBox(p: PdfPageObject, l: number, b: number, r: number, t: number): Box {
  const corners = [
    internals.convertPagePointToDevicePoint(doc!, p, { x: l, y: t }),
    internals.convertPagePointToDevicePoint(doc!, p, { x: r, y: b }),
    internals.convertPagePointToDevicePoint(doc!, p, { x: l, y: b }),
    internals.convertPagePointToDevicePoint(doc!, p, { x: r, y: t }),
  ]
  const xs = corners.map((c) => c.x)
  const ys = corners.map((c) => c.y)
  return { x: Math.min(...xs), y: Math.min(...ys), w: Math.max(...xs) - Math.min(...xs), h: Math.max(...ys) - Math.min(...ys) }
}

/** A region of the page drawn on a transparent background, as RGBA pixels. */
function renderRegion(pagePtr: number, r: Box, scale: number): { width: number; height: number; data: ArrayBuffer } {
  const width = Math.max(1, Math.round(r.w * scale))
  const height = Math.max(1, Math.round(r.h * scale))
  const bitmap = mod.FPDFBitmap_Create(width, height, 1)
  if (!bitmap) throw new Error('Couldn’t render the PDF artwork.')
  const matrix = scratch(24)
  const clip = scratch(16)
  try {
    mod.FPDFBitmap_FillRect(bitmap, 0, 0, width, height, 0x00000000)
    new Float32Array(heap().HEAPF32.buffer, matrix, 6).set([scale, 0, 0, scale, -scale * r.x, -scale * r.y])
    new Float32Array(heap().HEAPF32.buffer, clip, 4).set([0, 0, width, height])
    // FPDF_REVERSE_BYTE_ORDER (RGBA) | FPDF_RENDER_LIMITEDIMAGECACHE
    mod.FPDF_RenderPageBitmapWithMatrix(bitmap, pagePtr, matrix, clip, 0x10 | 0x200)
    const stride = mod.FPDFBitmap_GetStride(bitmap)
    const src = mod.FPDFBitmap_GetBuffer(bitmap)
    const out = new Uint8Array(width * height * 4)
    const bytes = heap().HEAPU8
    for (let y = 0; y < height; y++) out.set(bytes.subarray(src + y * stride, src + y * stride + width * 4), y * width * 4)
    return { width, height, data: out.buffer }
  } finally {
    mod.FPDFBitmap_Destroy(bitmap)
    free(matrix)
    free(clip)
  }
}

/** Some annotations in a region of the page, and nothing else on it, on a transparent background, or null when none shows there. */
function renderMarks(p: PdfPageObject, pagePtr: number, ids: string[], r: Box, scale: number): { width: number; height: number; data: ArrayBuffer } | null {
  const [width, height] = [r.w, r.h].map((v) => Math.max(1, Math.round(v * scale)))
  const out = drawn(width, height, false, (bitmap) => drawMarks(p, pagePtr, ids, r, scale, bitmap))
  for (let i = 3; i < out.length; i += 4) if (out[i]) return { width, height, data: out.buffer as ArrayBuffer }
  return null
}

/** What `draw` puts on a bitmap, as RGBA pixels. */
function drawn(width: number, height: number, white: boolean, draw: (bitmap: number) => void): Uint8Array {
  const bitmap = mod.FPDFBitmap_Create(width, height, 1)
  if (!bitmap) throw new Error('Couldn’t render the PDF artwork.')
  try {
    mod.FPDFBitmap_FillRect(bitmap, 0, 0, width, height, white ? 0xffffffff : 0)
    draw(bitmap)
    const stride = mod.FPDFBitmap_GetStride(bitmap)
    const src = mod.FPDFBitmap_GetBuffer(bitmap)
    const out = new Uint8Array(width * height * 4)
    const bytes = heap().HEAPU8
    for (let y = 0; y < height; y++) out.set(bytes.subarray(src + y * stride, src + y * stride + width * 4), y * width * 4)
    return out
  } finally {
    mod.FPDFBitmap_Destroy(bitmap)
  }
}

/** A place drawn three ways: with its words, without them, and the words alone (on nothing). */
interface Proof {
  width: number
  height: number
  all: Uint8Array
  none: Uint8Array
  alone: Uint8Array
}

/**
 * How much of the ink of the words in a box (in pixels) can be seen: where taking the words away changes the picture.
 * That goes for whatever hides them. `ink` is how much there is, and `whole` whether what's seen is about as
 * wide and high as the box, so nothing cuts it off. `most` is how solid it is at best, of 255.
 */
function seenIn(proof: Proof, x0: number, y0: number, x1: number, y1: number): { ink: number; share: number; whole: boolean; most: number } {
  const { width, height, all, none, alone } = proof
  const changeAt = (x: number, y: number) => {
    if (x < 0 || y < 0 || x >= width || y >= height) return 0
    const o = (y * width + x) * 4
    let change = 0
    for (let c = 0; c < 3; c++) {
      const [p, q] = [(all[o + c] * all[o + 3]) / 255 + 255 - all[o + 3], (none[o + c] * none[o + 3]) / 255 + 255 - none[o + 3]]
      change = Math.max(change, Math.abs(p - q))
    }
    return change
  }
  const [l, t, r, b] = [Math.max(0, Math.floor(x0)), Math.max(0, Math.floor(y0)), Math.min(width, Math.ceil(x1)), Math.min(height, Math.ceil(y1))]
  let most = 0
  for (let y = t; y < b; y++) for (let x = l; x < r; x++) most = Math.max(most, alone[(y * width + x) * 4 + 3])
  let ink = 0
  let seen = 0
  const at = [Infinity, Infinity, -Infinity, -Infinity]
  if (most > 0) {
    for (let y = t; y < b; y++) {
      for (let x = l; x < r; x++) {
        const o = (y * width + x) * 4
        const alpha = alone[o + 3]
        if (alpha * 2 < most) continue
        ink++
        const least = Math.max(2, alpha * 0.025)
        // (Under see-through shapes, letters can be drawn a pixel off.)
        let isSeen = changeAt(x, y) >= least
        for (let dy = -1; dy <= 1 && !isSeen; dy++) for (let dx = -1; dx <= 1 && !isSeen; dx++) isSeen = changeAt(x + dx, y + dy) >= least
        if (!isSeen) continue
        seen++
        at[0] = Math.min(at[0], x); at[1] = Math.min(at[1], y); at[2] = Math.max(at[2], x + 1); at[3] = Math.max(at[3], y + 1)
      }
    }
  }
  const whole = seen > 0 && at[2] - at[0] >= (x1 - x0) * 0.6 - 1.5 && at[3] - at[1] >= (y1 - y0) * 0.6 - 1.5
  return { ink, share: ink ? seen / ink : 0, whole, most }
}

/**
 * Text objects in groups that don't lie over each other. Taken away together, words written over others would
 * make those look as if they were seen.
 */
function apart(items: { obj: number; box: Box }[]): number[][] {
  const CELL = 24
  const placed = new Map<string, { box: Box; group: number }[]>()
  const groups: number[][] = []
  for (const { obj, box: b } of items) {
    // (Lines and letters next to each other touch a little.)
    const box = { x: b.x + 0.25, y: b.y + b.h * 0.15, w: Math.max(0.1, b.w - 0.5), h: b.h * 0.7 }
    const lists: { box: Box; group: number }[][] = []
    for (let y = Math.floor(box.y / CELL); y <= Math.floor((box.y + box.h) / CELL); y++) {
      for (let x = Math.floor(box.x / CELL); x <= Math.floor((box.x + box.w) / CELL); x++) {
        const key = `${x},${y}`
        if (!placed.has(key)) placed.set(key, [])
        lists.push(placed.get(key)!)
      }
    }
    const taken = new Set(lists.flatMap((list) => list.filter((o) => overlaps(o.box, box)).map((o) => o.group)))
    let group = 0
    while (taken.has(group)) group++
    ;(groups[group] ??= []).push(obj)
    for (const list of lists) list.push({ box, group })
  }
  return groups
}

/** Most groups of `apart` that are drawn one by one. */
const MOST_GROUPS = 12

/** Draws annotations on a bitmap that shows the region `r` of the page. */
function drawMarks(p: PdfPageObject, pagePtr: number, ids: string[], r: Box, scale: number, bitmap: number) {
  const matrix = scratch(24)
  try {
    for (const id of ids) {
      new Float32Array(heap().HEAPF32.buffer, matrix, 6).set([scale, 0, 0, scale, -scale * r.x, -scale * r.y])
      withAnnot(p, id, (annot) => mod.EPDF_RenderAnnotBitmap(bitmap, pagePtr, annot, AppearanceMode.Normal, matrix, 0x10))
    }
  } finally {
    free(matrix)
  }
}

/** Whether annotations over one hide it, or a good part. */
function isCovered(p: PdfPageObject, pagePtr: number, a: Annot, over: string[]): boolean {
  if (!over.length || a.box.w < 1 || a.box.h < 1) return false
  const scale = Math.min(2, Math.sqrt(500_000 / (a.box.w * a.box.h)))
  const [width, height] = [a.box.w, a.box.h].map((v) => Math.max(1, Math.round(v * scale)))
  const look = (ids: string[], white: boolean) => drawn(width, height, white, (bitmap) => drawMarks(p, pagePtr, ids, a.box, scale, bitmap))
  const { ink, share } = seenIn({ width, height, all: look([a.id, ...over], true), none: look(over, true), alone: look([a.id], false) }, 0, 0, width, height)
  return ink > 0 && share < 0.6
}

/**
 * What an annotation or field writes on the page, read off its own drawing, whatever the file says is in it: `null` when
 * it has no drawing. `plain` is whether it's words that can all be seen, and nothing but lines and boxes with them.
 * `covered` is whether they could, but for the annotations `over` it, and `lines` whether there's more than words.
 */
function drawnText(p: PdfPageObject, pagePtr: number, a: Annot, over: string[]): { text: string; plain: boolean; covered?: boolean; lines?: boolean } | null {
  return withAnnot(p, a.id, (annot) => {
    if (!mod.EPDFAnnot_HasAppearanceStream(annot, AppearanceMode.Normal)) return null
    const docPtr = mod.EPDFAnnot_ExportAppearanceAsDocument(annot)
    if (!docPtr) return { text: '', plain: false }
    const own = mod.FPDF_LoadPage(docPtr, 0)
    const tp = own ? mod.FPDFText_LoadPage(own) : 0
    const nums = scratch(32)
    const matrix = scratch(24)
    const clip = scratch(16)
    try {
      if (!tp) return { text: '', plain: false }
      const texts: number[] = []
      const rest: number[] = []
      let art = false
      const visit = (obj: number, depth: number) => {
        const type = mod.FPDFPageObj_GetType(obj)
        if (type === 5) {
          if (depth >= MAX_NESTING) art = true
          else for (let i = 0, n = mod.FPDFFormObj_CountObjects(obj); i < n; i++) visit(mod.FPDFFormObj_GetObject(obj, i), depth + 1)
          return
        }
        ;(type === 1 ? texts : rest).push(obj)
        // Pictures, and shapes with more to them than a box with round corners: letters can be drawn as those.
        if (type === 3 || type === 4 || (type === 2 && mod.FPDFPath_CountSegments(obj) > 40)) art = true
      }
      for (let i = 0, n = mod.FPDFPage_CountObjects(own); i < n; i++) visit(mod.FPDFPage_GetObject(own, i), 0)
      const chars: { at: number[]; obj: number }[] = []
      let text = ''
      for (let i = 0, count = mod.FPDFText_CountChars(tp); i < count; i++) {
        const code = mod.FPDFText_GetUnicode(tp, i)
        if (code >= 0x20 || code === 10) text += String.fromCodePoint(code)
        if (code <= 0x20 || code === 0xa0 || mod.FPDFText_IsGenerated(tp, i) === 1) continue
        if (mod.FPDFText_GetCharBox(tp, i, nums, nums + 8, nums + 16, nums + 24)) chars.push({ at: [0, 8, 16, 24].map((o) => getD(nums + o)), obj: mod.FPDFText_GetTextObject(tp, i) })
      }
      text = text.trim()
      const [pw, ph] = [mod.FPDF_GetPageWidthF(own), mod.FPDF_GetPageHeightF(own)]
      if (art || !(pw > 0) || !(ph > 0) || a.box.w < 1 || a.box.h < 1) return { text, plain: false }
      if (!text) return { text, plain: true }

      const scale = Math.min(3, Math.sqrt(500_000 / (a.box.w * a.box.h)))
      const [width, height] = [a.box.w, a.box.h].map((v) => Math.max(1, Math.round(v * scale)))
      // From its own points, down from its top left, to pixels of the page as it's turned.
      const [u, v] = p.rotation % 2 ? [width / ph, height / pw] : [width / pw, height / ph]
      const m = [[u, 0, 0, v, 0, 0], [0, v, -u, 0, width, 0], [-u, 0, 0, -v, width, height], [0, -v, u, 0, 0, height]][p.rotation % 4]
      const draw = (bitmap: number) => {
        new Float32Array(heap().HEAPF32.buffer, matrix, 6).set(m)
        new Float32Array(heap().HEAPF32.buffer, clip, 4).set([0, 0, width, height])
        mod.FPDF_RenderPageBitmapWithMatrix(bitmap, own, matrix, clip, 0x10 | 0x200)
      }
      const without = <T>(objs: number[], look: () => T): T => {
        for (const obj of objs) mod.FPDFPageObj_SetIsActive(obj, false)
        try {
          return look()
        } finally {
          for (const obj of objs) mod.FPDFPageObj_SetIsActive(obj, true)
        }
      }
      // Where each piece of text is, by its characters.
      const boxes = new Map<number, Box>()
      for (const { at: [left, right, bottom, top], obj } of chars) {
        const box = { x: left, y: ph - top, w: right - left, h: top - bottom }
        boxes.set(obj, boxes.has(obj) ? unionBox(boxes.get(obj)!, box) : box)
      }
      const groups = apart([...boxes].map(([obj, box]) => ({ obj, box })))
      if (groups.length > MOST_GROUPS) return { text, plain: false }
      const alone = without(rest, () => drawn(width, height, false, draw))
      const isPlain = (marks: string[]) => {
        const look = () => drawn(width, height, true, (bitmap) => {
          draw(bitmap)
          drawMarks(p, pagePtr, marks, a.box, scale, bitmap)
        })
        const none = without(texts, look)
        return groups.every((group) => {
          const own = new Set(group)
          const all = without(texts.filter((obj) => !own.has(obj)), look)
          const some = groups.length > 1 ? without([...rest, ...texts.filter((obj) => !own.has(obj))], () => drawn(width, height, false, draw)) : alone
          const proof = { width, height, all, none, alone: some }
          return chars.every(({ at: [left, right, bottom, top], obj }) => {
            if (!own.has(obj)) return true
            const at = [[left, ph - top], [right, ph - bottom]].map(([x, y]) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]])
            const { share, whole } = seenIn(proof, Math.min(at[0][0], at[1][0]), Math.min(at[0][1], at[1][1]), Math.max(at[0][0], at[1][0]), Math.max(at[0][1], at[1][1]))
            return whole && share >= 0.6
          })
        })
      }
      const copy = drawn(width, height, true, draw)
      // The copy has to look as the page does, and nothing in it be see-through.
      const real = drawn(width, height, true, (bitmap) => drawMarks(p, pagePtr, [a.id], a.box, scale, bitmap))
      let [ink, most, off] = [0, 0, 0]
      for (let o = 0; o < real.length; o += 4) {
        if (alone[o + 3] > 100) ink++
        most = Math.max(most, alone[o + 3])
        if (Math.abs(real[o] - copy[o]) + Math.abs(real[o + 1] - copy[o + 1]) + Math.abs(real[o + 2] - copy[o + 2]) > 300) off++
      }
      if (most < 180 || off > ink * 0.25 + 8 || !isPlain([])) return { text, plain: false }
      const covered = over.length > 0 && !isPlain(over)
      return { text, plain: !covered, covered, lines: rest.length > 0 }
    } finally {
      free(nums)
      free(matrix)
      free(clip)
      if (tp) mod.FPDFText_ClosePage(tp)
      if (own) mod.FPDF_ClosePage(own)
      mod.FPDF_CloseDocument(docPtr)
    }
  }) ?? null
}

/** Whether text lies in a grid: two rows or more of two cells or more, whose columns line up (left, right or centred). */
function isGrid(cells: LayoutFragment[]): boolean {
  const rows: LayoutFragment[][] = []
  for (const cell of [...cells].sort((a, b) => a.baseline - b.baseline)) {
    const row = rows.find((r) => Math.abs(r[0].baseline - cell.baseline) < cell.size * 0.5)
    if (row) row.push(cell)
    else rows.push([cell])
  }
  const full = rows.filter((r) => r.length >= 2)
  const lined = (a: LayoutFragment[], b: LayoutFragment[]) =>
    a.filter((x) => b.some((y) => Math.abs(x.x - y.x) < 2 || Math.abs(x.x + x.w - (y.x + y.w)) < 2 || Math.abs(x.x + x.w / 2 - (y.x + y.w / 2)) < 2)).length >= 2
  return full.some((a, i) => full.slice(i + 1).some((b) => lined(a, b)))
}

/** Most pixels a picture is drawn with: about 24 MB of RGBA. */
const MAX_PICTURE_PIXELS = 6_000_000

async function layout(key: number, withPictures: boolean, math = false): Promise<PageLayout> {
  const p = page(key)
  const annots = await annotations(key).catch(() => [] as Annot[])
  const links = annots.flatMap((a) => (a.link?.url ? [{ box: a.box, url: a.link.url }] : []))
  // (What's hidden, or outside the page as it's shown, isn't to be read. Fields can be hidden one way more.)
  const flagged = (a: Annot, flags: string[]) => flags.some((flag) => (a.raw.flags as readonly string[] | undefined)?.includes(flag))
  const showing = annots.filter((a) => {
    const b = a.box
    return b.x < p.size.width && b.y < p.size.height && b.x + b.w > 0 && b.y + b.h > 0 && !flagged(a, ['hidden', 'noView', ...(a.field ? ['invisible'] : [])])
  })
  const whole = ({ box: b }: Annot) => b.x > -1 && b.y > -1 && b.x + b.w < p.size.width + 1 && b.y + b.h < p.size.height + 1
  // The copy has the words the page shows, not others the file has for them. When those are the same,
  // they're the file's, which has the breaks between lines right.
  const letters = (t: string) => t.replace(/\s+/g, '')
  const wordsOf = (drawn: string, said: string) => (letters(drawn) === letters(said) ? said : drawn).replace(/\r\n?/g, '\n')
  const pc = ctx().acquirePage(p.index)
  // The page's text read without what's hidden, when some is.
  const ownTexts: number[] = []
  // What's drawn over it, and those of them that hide it: they go in one picture with it, so it stays hidden.
  const overIt = (a: Annot) => showing.slice(showing.indexOf(a) + 1).filter((o) => o.type !== PdfAnnotationSubtype.LINK && o.type !== PdfAnnotationSubtype.POPUP && overlaps(a.box, o.box))
  const covers = new Set<Annot>()
  const textOf = (a: Annot) => {
    const over = overIt(a)
    const found = drawnText(p, pc.pagePtr, a, over.map((o) => o.id))
    if (found?.covered) for (const o of over) covers.add(o)
    return found
  }
  const fieldOf = (a: Annot): LayoutField | null => {
    const f = a.field
    if (!f || !['text', 'checkbox', 'radio', 'combo', 'list'].includes(f.kind) || !whole(a)) return null
    // A list says what's picked in the file's own codes; the page shows the options' names.
    const picked = f.options.filter((o) => o.selected).map((o) => o.label)
    let value = picked.join(', ') || f.value
    // A box is ticked when it's drawn so.
    const state = f.kind === 'checkbox' || f.kind === 'radio' ? withAnnot(p, a.id, (annot) => annotString(annot, 'AS')) : ''
    const checked = state ? state !== 'Off' : f.checked
    // (A list scrolls, so it says what's picked in it, shown or not.)
    if (f.kind === 'text' || f.kind === 'combo') {
      const found = textOf(a)
      if (found && !found.plain) return null
      if (f.password) {
        if (f.value || found?.text) return null
      } else if (found) {
        // A dropdown drawn with the code of what's picked still shows its name.
        const code = f.kind === 'combo' && picked.length > 0 && letters(found.text) === letters(f.value)
        if (!code) value = wordsOf(found.text, value)
      }
    } else {
      const over = overIt(a)
      if (isCovered(p, pc.pagePtr, a, over.map((o) => o.id))) {
        for (const o of over) covers.add(o)
        return null
      }
    }
    return { ...a.box, kind: f.kind, name: f.name, value: f.password ? '' : value, checked, multiline: f.multiline, size: f.fontSize, options: f.options.map((o) => o.label) }
  }
  // Text typed on the page is text. (On a turned page, or turned itself, it's drawn with the rest.)
  const noteOf = (a: Annot): LayoutNote | null => {
    const raw = a.raw as PdfAnnotationObject & { fontSize?: number; fontColor?: string; fontFamily?: number; textAlign?: number; color?: string; opacity?: number; rotation?: number; calloutLine?: unknown }
    if (a.type !== PdfAnnotationSubtype.FREETEXT || !whole(a) || p.rotation || raw.rotation || (raw.opacity ?? 1) < 1) return null
    const found = textOf(a)
    // (One with a line that points somewhere is drawn, line and all.)
    if (!found?.plain || !found.text || (raw.calloutLine && found.lines)) return null
    const style = (raw.fontFamily ?? 4) % 4
    return {
      ...a.box, text: wordsOf(found.text, raw.contents ?? ''), size: raw.fontSize || 12, font: ['Courier New', 'Arial', 'Times New Roman'][Math.floor((raw.fontFamily ?? 4) / 4)] ?? 'Arial',
      bold: style === 1 || style === 2, italic: style >= 2, align: (['left', 'center', 'right'] as const)[raw.textAlign ?? 0] ?? 'left',
      color: raw.fontColor, fill: raw.color,
    }
  }
  const fields: LayoutField[] = []
  const notes: LayoutNote[] = []
  const written = new Set<Annot>()
  try {
    const read = showing.map((a) => [a, fieldOf(a), noteOf(a)] as const)
    for (const [a, field, note] of read) {
      if ((!field && !note) || covers.has(a)) continue
      if (field) fields.push(field)
      if (note) notes.push(note)
      written.add(a)
    }
  } catch (e) {
    pc.release()
    throw e
  }
  // Everything else on top of the page is drawn as it is: stamps, signatures, highlights, fields the page's edge cuts.
  const drawnAlone = showing.filter((a) => a.type !== PdfAnnotationSubtype.LINK && a.type !== PdfAnnotationSubtype.POPUP && !written.has(a))
  const ink = scratch(32)
  const rect = scratch(16)
  const point = scratch(16)
  const rgba = scratch(16)
  const matrix = scratch(24)
  try {
    // Lines, boxes, pictures and drawings.
    const rules: LayoutRule[] = []
    const boxes: LayoutBox[] = []
    const paint: { fill: string; x: number; y: number; w: number; h: number }[] = []
    const roundedBoxes: LayoutBox[] = []
    const images: { box: Box; scale: number }[] = []
    const shapes: { box: Box; curved: boolean; parts: number }[] = []
    const others: number[] = []
    const texts: number[] = []
    const photos: number[] = []
    // Words that something may hide: they're under what's drawn later, or something cuts them. (Whether it does is
    // for `seenIn` to say.) The grid has what was last drawn over each part of the page.
    const doubtful = new Set<number>()
    const clipped = new Set<number>()
    const CELL = 4
    const [across, down] = [Math.ceil(p.size.width / CELL) + 1, Math.ceil(p.size.height / CELL) + 1]
    const latest = new Int32Array(Math.min(4_000_000, across * down))
    const cells = (b: Box, each: (from: number, to: number) => boolean | void) => {
      // Those whose middle is in the box, and the one the box's own middle is in.
      const [mx, my] = [Math.floor((b.x + b.w / 2) / CELL), Math.floor((b.y + b.h / 2) / CELL)]
      const [x0, x1] = [Math.max(0, Math.min(mx, Math.ceil(b.x / CELL - 0.5))), Math.min(across - 1, Math.max(mx, Math.floor((b.x + b.w) / CELL - 0.5)))]
      if (x1 < x0) return
      for (let y = Math.max(0, Math.min(my, Math.ceil(b.y / CELL - 0.5))), end = Math.min(down - 1, Math.max(my, Math.floor((b.y + b.h) / CELL - 0.5))); y <= end; y++) {
        if (each(y * across + x0, y * across + x1 + 1)) return
      }
    }
    const drawnTexts: { obj: number; box: Box; at: number }[] = []
    // What color each thing that was drawn over a part of the page is, and words of the color they're on.
    const colorOf = new Map<number, string>()
    const photoOrders = new Set<number>()
    const blank: Box[] = []
    let drawnSoFar = 0
    let tooDeep = false
    const pageBox = { x: 0, y: 0, w: p.size.width, h: p.size.height }
    const pageArea = p.size.width * p.size.height
    const seg = scratch(8)
    const bounds = scratch(24)
    const readColor = (fill: boolean, obj: number): { hex: string; alpha: number; white: boolean } | null => {
      const ok = fill
        ? mod.FPDFPageObj_GetFillColor(obj, rgba, rgba + 4, rgba + 8, rgba + 12)
        : mod.FPDFPageObj_GetStrokeColor(obj, rgba, rgba + 4, rgba + 8, rgba + 12)
      if (!ok) return null
      const [r, g, b, ca] = [0, 4, 8, 12].map((o) => mod.pdfium.getValue(rgba + o, 'i32') & 0xff)
      // (What's see-through is as light as it looks on paper.)
      const [cr, cg, cb] = [r, g, b].map((v) => Math.round(255 - ((255 - v) * ca) / 255))
      return {
        hex: ((1 << 24) | (cr << 16) | (cg << 8) | cb).toString(16).slice(1).toUpperCase(),
        alpha: ca,
        white: cr >= 250 && cg >= 250 && cb >= 250,
      }
    }
    const pushRule = (b: Box, color?: string) => {
      rules.push(color && color !== '000000' ? { ...b, color } : b)
    }
    const strokeLines = (obj: number, toPage: Matrix, width: number, color?: string) => {
      if (!mod.FPDFPageObj_GetMatrix(obj, bounds)) return
      const [a, b, c, d, e, f] = compose(toPage, [0, 4, 8, 12, 16, 20].map((o) => getF(bounds + o)) as Matrix)
      const t = Math.min(4, Math.max(0.25, width))
      let last: Box | null = null
      let first: Box | null = null
      const line = (p: Box, q: Box) => {
        const [w, h] = [Math.abs(p.x - q.x), Math.abs(p.y - q.y)]
        if (h <= 0.5 && w >= 4) pushRule({ x: Math.min(p.x, q.x), y: (p.y + q.y - t) / 2, w, h: t }, color)
        else if (w <= 0.5 && h >= 4) pushRule({ x: (p.x + q.x - t) / 2, y: Math.min(p.y, q.y), w: t, h }, color)
      }
      for (let i = 0, n = mod.FPDFPath_CountSegments(obj); i < n && rules.length < 20_000; i++) {
        const s = mod.FPDFPath_GetPathSegment(obj, i)
        if (!mod.FPDFPathSegment_GetPoint(s, rect, rect + 4)) continue
        const [x, y] = [getF(rect), getF(rect + 4)]
        const at = displayBox(p, a * x + c * y + e, b * x + d * y + f, a * x + c * y + e, b * x + d * y + f)
        if (mod.FPDFPathSegment_GetType(s) === 2) first = at
        else if (last) line(last, at)
        last = at
        if (mod.FPDFPathSegment_GetClose(s) && first && last) line(last, first)
      }
    }
    // Every painted area in order, white ones too: white can cover part of a shaded header.
    const paintArea = (obj: number, toPage: Matrix, box: Box, fill: string) => {
      const n = mod.FPDFPath_CountSegments(obj)
      if (n > 2000 || !mod.FPDFPageObj_GetMatrix(obj, bounds)) return
      const [a, b, c, d, e, f] = compose(toPage, [0, 4, 8, 12, 16, 20].map((o) => getF(bounds + o)) as Matrix)
      const outlines: [number, number][][] = []
      let square = true
      for (let i = 0; i < n && square; i++) {
        const s = mod.FPDFPath_GetPathSegment(obj, i)
        const kind = mod.FPDFPathSegment_GetType(s)
        if (kind === 1) square = false
        if (!mod.FPDFPathSegment_GetPoint(s, rect, rect + 4)) continue
        const [x, y] = [getF(rect), getF(rect + 4)]
        const at = displayBox(p, a * x + c * y + e, b * x + d * y + f, a * x + c * y + e, b * x + d * y + f)
        if (kind === 2) outlines.push([])
        const points = outlines[outlines.length - 1]
        const last = points?.[points.length - 1]
        if (last && Math.abs(last[0] - at.x) > 0.5 && Math.abs(last[1] - at.y) > 0.5) square = false
        points?.push([at.x, at.y])
      }
      if (square) for (const r of rectangles(outlines)) paint.push({ ...r, fill })
      // Rounded corners: near enough the box.
      else if (outlines.length === 1 && n <= 20) paint.push({ ...box, fill })
    }
    /** What an object is cut to, or `null` when it's cut to something else than a box. */
    const cutTo = (obj: number, toPage: Matrix, outer: Box | null): Box | null => {
      const clip = mod.FPDFPageObj_GetClipPath(obj)
      const paths = clip ? mod.FPDFClipPath_CountPaths(clip) : 0
      let cut = outer
      for (let k = 0; k < paths && cut; k++) {
        const segments = mod.FPDFClipPath_CountPathSegments(clip, k)
        if (segments > 6) return null
        const [xs, ys]: number[][] = [[], []]
        for (let q = 0; q < segments; q++) {
          const segment = mod.FPDFClipPath_GetPathSegment(clip, k, q)
          if (!segment || !mod.FPDFPathSegment_GetPoint(segment, rect, rect + 4)) continue
          const [x, y] = [getF(rect), getF(rect + 4)]
          const at = displayBox(p, toPage[0] * x + toPage[2] * y + toPage[4], toPage[1] * x + toPage[3] * y + toPage[5], toPage[0] * x + toPage[2] * y + toPage[4], toPage[1] * x + toPage[3] * y + toPage[5])
          xs.push(at.x)
          ys.push(at.y)
        }
        if (!xs.length) continue
        const box = [xs, ys].every((all) => all.every((v) => v - Math.min(...all) < 0.5 || Math.max(...all) - v < 0.5))
        const corners = new Set(xs.map((x, i) => `${x - Math.min(...xs) < 0.5},${ys[i] - Math.min(...ys) < 0.5}`)).size
        // (Cut to nothing is a box too.)
        if (!box || (corners < 4 && Math.max(...xs) - Math.min(...xs) > 0.5 && Math.max(...ys) - Math.min(...ys) > 0.5)) return null
        const [x, y] = [Math.max(cut.x, Math.min(...xs)), Math.max(cut.y, Math.min(...ys))]
        cut = { x, y, w: Math.min(cut.x + cut.w, Math.max(...xs)) - x, h: Math.min(cut.y + cut.h, Math.max(...ys)) - y }
      }
      return cut
    }
    const visit = (obj: number, toPage: Matrix, depth: number, cut: Box | null, faint = false) => {
      const type = mod.FPDFPageObj_GetType(obj)
      if ((type === 1 || type === 5) && !faint) faint = !!mod.FPDFPageObj_HasTransparency(obj)
      if (type === 5 /* form */) {
        if (depth >= MAX_NESTING) tooDeep = true
        if (depth >= MAX_NESTING || !mod.FPDFPageObj_GetMatrix(obj, bounds)) return
        const within = cutTo(obj, toPage, cut)
        const inner = compose(toPage, [0, 4, 8, 12, 16, 20].map((o) => getF(bounds + o)) as Matrix)
        const n = mod.FPDFFormObj_CountObjects(obj)
        for (let i = 0; i < n; i++) visit(mod.FPDFFormObj_GetObject(obj, i), inner, depth + 1, within, faint)
        return
      }
      ;(type === 3 ? photos : others).push(obj)
      if (type === 1) texts.push(obj)
      if (!mod.FPDFPageObj_GetBounds(obj, bounds, bounds + 4, bounds + 8, bounds + 12)) return
      const [l, bt, r, t] = [getF(bounds), getF(bounds + 4), getF(bounds + 8), getF(bounds + 12)]
      const [ma, mb, mc, md, me, mf] = toPage
      const xs = [l * ma + bt * mc + me, r * ma + bt * mc + me, l * ma + t * mc + me, r * ma + t * mc + me]
      const ys = [l * mb + bt * md + mf, r * mb + bt * md + mf, l * mb + t * md + mf, r * mb + t * md + mf]
      const box = displayBox(p, Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys))
      if (!overlaps(box, pageBox)) return
      drawnSoFar++
      if (type === 1) {
        const own = cutTo(obj, toPage, cut)
        const inside = own && box.x > own.x - 2 && box.y > own.y - 2 && box.x + box.w < own.x + own.w + 2 && box.y + box.h < own.y + own.h + 2
        if (!inside || faint) doubtful.add(obj)
        if (!inside) clipped.add(obj)
        drawnTexts.push({ obj, box, at: drawnSoFar })
        const under = latest[Math.min(down - 1, Math.max(0, Math.floor((box.y + box.h / 2) / CELL))) * across + Math.min(across - 1, Math.max(0, Math.floor((box.x + box.w / 2) / CELL)))]
        const behind = under ? colorOf.get(under) : 'FFFFFF'
        if (behind && readColor(true, obj)?.hex === behind) blank.push(box)
        return
      }
      let rawFilled = false
      let rawStroked = false
      if (type === 2 && mod.FPDFPath_GetDrawMode(obj, seg, seg + 4)) {
        rawFilled = mod.pdfium.getValue(seg, 'i32') !== 0
        rawStroked = mod.pdfium.getValue(seg + 4, 'i32') !== 0
      }
      const fillCol = rawFilled ? readColor(true, obj) : null
      // (A thin line hides nothing.)
      let covers: Box | null = Math.min(box.w, box.h) > 2 || (type === 2 && !rawFilled) ? box : null
      if (type === 2 && !rawFilled) {
        const drawn = mod.FPDFPageObj_GetStrokeWidth(obj, bounds) ? getF(bounds) : 1
        const own = drawn > 0 && mod.FPDFPageObj_GetMatrix(obj, bounds) ? compose(toPage, [0, 4, 8, 12, 16, 20].map((o) => getF(bounds + o)) as Matrix) : toPage
        const width = drawn * Math.max(Math.hypot(own[0], own[1]), Math.hypot(own[2], own[3]))
        covers = rawStroked && width >= 3 ? { x: box.x - width / 2, y: box.y - width / 2, w: box.w + width, h: box.h + width } : null
      }
      if (covers) {
        cells(covers, (from, to) => void latest.fill(drawnSoFar, from, to))
        if (fillCol?.alpha === 255) colorOf.set(drawnSoFar, fillCol.hex)
        if (type === 3) photoOrders.add(drawnSoFar)
      }
      if (type === 4) return
      if (type === 3) {
        // Some converters draw a fraction's line as a picture.
        if (box.h <= 2.5 && box.w >= 3 && math) return pushRule(box)
        if (box.w < 4 || box.h < 4) return
        const px = scratch(8)
        const pixels = mod.FPDFImageObj_GetImagePixelSize(obj, px, px + 4) ? mod.pdfium.getValue(px, 'i32') : 0
        free(px)
        images.push({ box, scale: Math.min(3, Math.max(1.5, pixels / Math.max(1, box.w))) })
        return
      }
      // A path: a rule, a filled/stroked box, or a drawn shape.
      if (!rawFilled && !rawStroked) return
      const strokeCol = rawStroked ? readColor(false, obj) : null
      const filled = rawFilled && (!fillCol || fillCol.alpha >= 8)
      const stroked = rawStroked && (!strokeCol || strokeCol.alpha >= 8)
      if (!filled && !stroked) return
      if (filled && fillCol && box.w > 2.5 && box.h > 2.5 && paint.length < 20_000) paintArea(obj, toPage, box, fillCol.white ? 'FFFFFF' : fillCol.hex)
      if (Math.min(box.w, box.h) <= 4 && Math.max(box.w, box.h) >= 8 && (stroked ? strokeCol?.white : fillCol?.white) && paint.length < 20_000) paint.push({ ...box, fill: 'FFFFFF' })
      if (filled && !stroked && fillCol?.white) return
      let strokeWidth: number | undefined
      if (stroked && mod.FPDFPageObj_GetStrokeWidth(obj, point)) {
        const width = getF(point)
        // The width is in the path's own units.
        const own = mod.FPDFPageObj_GetMatrix(obj, bounds) ? (Math.hypot(getF(bounds), getF(bounds + 4)) + Math.hypot(getF(bounds + 8), getF(bounds + 12))) / 2 : 1
        const matScale = ((Math.hypot(ma, mb) + Math.hypot(mc, md)) / 2) * (own > 0 ? own : 1)
        const sw = width * (matScale > 0 ? matScale : 1)
        if (Number.isFinite(sw) && sw > 0) strokeWidth = Math.max(0.25, Math.min(24, sw))
      }
      const ruleColor = stroked && strokeCol && !strokeCol.white ? strokeCol.hex : filled && fillCol && !fillCol.white ? fillCol.hex : undefined
      if ((box.h <= 2.5 && box.w >= (math ? 2 : 4)) || (box.w <= 2.5 && box.h >= 4)) {
        if (!stroked || !strokeCol?.white) pushRule(box, ruleColor)
        return
      }
      const n = mod.FPDFPath_CountSegments(obj)
      let curved = false
      let slanted = false
      let parts = 0
      let sides = 0
      let px: number | null = null
      let py = 0
      for (let i = 0; i < n && !(curved && slanted); i++) {
        const s = mod.FPDFPath_GetPathSegment(obj, i)
        const kind = mod.FPDFPathSegment_GetType(s)
        if (kind === 1) curved = true
        if (kind === 2) parts++
        if (kind === 0) sides++
        if (!mod.FPDFPathSegment_GetPoint(s, rect, rect + 4)) continue
        const [x, y] = [getF(rect), getF(rect + 4)]
        if (kind === 0 && px !== null && Math.abs(x - px) > 0.5 && Math.abs(y - py) > 0.5) slanted = true
        px = x
        py = y
      }
      // CSS borders with different widths on adjacent sides render as thin mitered trapezoids
      // (filled, 4-6 segments, slanted 45-degree ends). Treat them as rules or accent border strips.
      const thinStrip = !curved && n <= 6 && parts <= 1 && ((box.h <= 6 && box.w >= 10) || (box.w <= 6 && box.h >= 10))
      if (thinStrip && filled && fillCol && !fillCol.white) {
        if (box.h <= 2.5 || box.w <= 2.5) {
          pushRule(box, fillCol.hex)
        } else {
          boxes.push({ ...box, fill: fillCol.hex })
        }
        return
      }
      if (curved || slanted) {
        shapes.push({ box, curved: true, parts: 1 })
        // A single rounded rectangle enclosing text may be a callout box rather than a diagram.
        if (curved && !slanted && parts <= 1 && sides >= 2 && n <= 20 && box.w >= 40 && box.h >= 16 && box.w * box.h < pageArea * 0.75) {
          const fill = filled && fillCol && !fillCol.white ? fillCol.hex : undefined
          const stroke = stroked && strokeCol && !strokeCol.white ? strokeCol.hex : undefined
          if (fill || stroke) roundedBoxes.push({ ...box, ...(fill ? { fill } : {}), ...(stroke ? { stroke, strokeWidth } : {}) })
        }
        return
      }
      // Many lines drawn at once: a whole table's borders can be one path.
      if (stroked && !filled && !strokeCol?.white && parts > 1 && n <= 4000) strokeLines(obj, toPage, strokeWidth ?? 0.5, strokeCol?.hex)
      // Axis-aligned rectangular path (or compound multi-rect path such as a bar chart's bars).
      if (filled && box.w > 2.5 && box.h > 2.5 && box.w * box.h < pageArea * 0.75) {
        shapes.push({ box, curved: false, parts: Math.max(1, parts) })
      }
      if (parts <= 1 && n <= 8 && box.w > 2.5 && box.h > 2.5) {
        const fill = filled && fillCol && !fillCol.white ? fillCol.hex : undefined
        const stroke = stroked && strokeCol && !strokeCol.white ? strokeCol.hex : undefined
        if (fill || stroke) {
          boxes.push({ ...box, ...(fill ? { fill } : {}), ...(stroke ? { stroke, strokeWidth } : {}) })
        }
        if (stroke && box.w > 4 && box.h > 4) {
          const t = Math.min(2.5, Math.max(0.5, strokeWidth ?? 0.5))
          pushRule({ x: box.x, y: box.y, w: box.w, h: t }, stroke)
          pushRule({ x: box.x, y: box.y + box.h - t, w: box.w, h: t }, stroke)
          pushRule({ x: box.x, y: box.y, w: t, h: box.h }, stroke)
          pushRule({ x: box.x + box.w - t, y: box.y, w: t, h: box.h }, stroke)
        }
      }
    }
    const n = mod.FPDFPage_CountObjects(pc.pagePtr)
    for (let i = 0; i < n; i++) visit(mod.FPDFPage_GetObject(pc.pagePtr, i), [1, 0, 0, 1, 0, 0], 0, pageBox)
    free(seg)
    free(bounds)

    // Drawings: charts, diagrams and standalone vector shapes (icons, arrows, badges) without
    // substantial prose inside. Shaded tables and callout boxes stay editable text.
    const centerIn = (outer: Box, b: Box) => {
      const cx = b.x + b.w / 2
      const cy = b.y + b.h / 2
      return cx >= outer.x && cx <= outer.x + outer.w && cy >= outer.y && cy <= outer.y + outer.h
    }
    const without = <T>(objs: number[], look: () => T): T => {
      for (const obj of objs) mod.FPDFPageObj_SetIsActive(obj, false)
      try {
        return look()
      } finally {
        for (const obj of objs) mod.FPDFPageObj_SetIsActive(obj, true)
      }
    }
    const areaOf = (b: Box): Box => {
      const [x, y] = [Math.max(0, b.x), Math.max(0, b.y)]
      return { x, y, w: Math.max(1, Math.min(p.size.width, b.x + b.w) - x), h: Math.max(1, Math.min(p.size.height, b.y + b.h) - y) }
    }
    // Words that are painted over or cut off aren't part of the page as it's seen. Text that's all hidden is switched off
    // before the page's text is read, as PDFium tells of only one of two letters in about the same place: it would leave
    // out what was written over it. (Under a picture it stays: it may be a scan of it.)
    const cutOff = new Set(doubtful)
    const muddled: Box[] = []
    for (const { obj, box, at } of drawnTexts) {
      cells(box, (from, to) => {
        for (let c = from; c < to; c++) if (latest[c] > at) return !!doubtful.add(obj)
      })
    }
    /** Whether a picture was drawn last, and after the `at`th thing, over the middle of a box. */
    const isUnderPhoto = (b: Box, at: number) => {
      const last = latest[Math.min(down - 1, Math.max(0, Math.floor((b.y + b.h / 2) / CELL))) * across + Math.min(across - 1, Math.max(0, Math.floor((b.x + b.w / 2) / CELL)))]
      return last > at && photoOrders.has(last)
    }
    const partOf = (b: Box, part: number): Box => ({ ...b, x: b.x + b.w * (part - 0.5) })
    const off = new Set<number>()
    // Text that's hidden in part, whose letters are asked about as they're read.
    const partly = new Map<number, (b: Box) => boolean>()
    const lapped = new Set<number>()
    const asked = drawnTexts.filter(({ obj }) => doubtful.has(obj) && !INVISIBLE.has(mod.FPDFTextObj_GetTextRenderMode(obj)))
    if (asked.length && !tooDeep) {
      const area = areaOf(asked.reduce((all: Box, t) => unionBox(all, t.box), asked[0].box))
      const scale = Math.min(2, Math.sqrt(1_000_000 / (area.w * area.h)))
      const look = () => {
        const { width, height, data } = renderRegion(pc.pagePtr, area, scale)
        return { width, height, pixels: new Uint8Array(data) }
      }
      // (Other words are left out of this: they hide none, and may be written over what does. So words that lie over
      // each other are looked at apart.)
      const { width, height, pixels: none } = without(texts, look)
      const groups = apart(asked)
      if (groups.length > MOST_GROUPS) groups.push(groups.splice(MOST_GROUPS).flat())
      const placeOf = new Map(asked.map((t) => [t.obj, t]))
      for (const group of groups) {
        const own = new Set(group)
        const all = without(texts.filter((obj) => !own.has(obj)), look).pixels
        const alone = without([...others.filter((obj) => !own.has(obj)), ...photos], look).pixels
        const seen = ({ x, y, w, h }: Box) => seenIn({ width, height, all, none, alone }, (x - area.x) * scale, (y - area.y) * scale, (x + w - area.x) * scale, (y + h - area.y) * scale)
        for (const obj of group) {
          const { box, at } = placeOf.get(obj)!
          const { ink, share, most } = seen({ x: box.x, y: box.y + box.h * 0.15, w: box.w, h: box.h * 0.7 })
          // (What's cut can be cut between its letters: those are asked about whatever shows of the rest.)
          if (!clipped.has(obj) && (ink ? share > 0.995 && (most >= 13 || !cutOff.has(obj)) : !cutOff.has(obj))) continue
          const photo = Array.from({ length: 21 }, (_, i) => i / 20).some((part) => isUnderPhoto(partOf(box, part), at))
          if (photo) muddled.push(box)
          // (However little shows, it can be a minus sign.)
          if (!photo && (!ink || !share || (most < 13 && cutOff.has(obj)))) off.add(obj)
          else {
            partly.set(obj, (b) => {
              if ([0.1, 0.5, 0.9].some((part) => isUnderPhoto(partOf(b, part), at))) return false
              const { ink, share } = seen({ x: b.x + b.w * 0.1, y: b.y, w: b.w * 0.8, h: b.h })
              return ink ? share < 0.3 : cutOff.has(obj)
            })
          }
        }
      }
      // Those that other words lie over are read apart from them, for the same reason.
      for (const { obj, box } of asked) {
        if (!partly.has(obj)) continue
        const over = ({ box: o }: { box: Box }) => Math.min(box.x + box.w, o.x + o.w) - Math.max(box.x, o.x) > 0.5 && Math.min(box.y + box.h, o.y + o.h) - Math.max(box.y, o.y) > Math.min(box.h, o.h) * 0.3
        if (drawnTexts.some((o) => o.obj !== obj && !off.has(o.obj) && over(o))) lapped.add(obj)
      }
    }
    /** The page's text without some of it. (Switched off, text still counts as what the same words written over it repeat, so it's moved away too.) */
    const readWithout = (away: number[]): number => {
      const moved = away.flatMap((obj) => {
        const own = scratch(24)
        if (!mod.FPDFPageObj_GetMatrix(obj, own)) {
          free(own)
          return []
        }
        const [e, f] = [getF(own + 16), getF(own + 20)]
        return [{ obj, own, e, f }]
      })
      const put = (by: number) => {
        for (const { obj, own, e, f } of moved) {
          new Float32Array(heap().HEAPF32.buffer, own + 16, 2).set([e + by, f + by])
          mod.FPDFPageObj_SetMatrix(obj, own)
        }
      }
      try {
        put(50_000)
        const read = without(away, () => mod.FPDFText_LoadPage(pc.pagePtr))
        ownTexts.push(read)
        return read
      } finally {
        put(0)
        for (const { own } of moved) free(own)
      }
    }
    const textPages = off.size || lapped.size ? [readWithout([...off, ...lapped])] : [pc.getTextPage()]
    if (lapped.size) {
      const groups = apart(asked.filter(({ obj }) => lapped.has(obj)))
      if (groups.length > MOST_GROUPS) groups.push(groups.splice(MOST_GROUPS).flat())
      for (const group of groups) {
        const own = new Set(group)
        textPages.push(readWithout(texts.filter((obj) => !own.has(obj))))
      }
    }
    // Two copies of some words can both show, in part or whole: a letter that was read in one isn't in another.
    const TILE = 16
    const lettersRead = new Map<string, { box: Box; ch: string; page: number }[]>()
    // How far off the last such letter was: the rest of its word is as far, as that of a shadow.
    let shift = { page: 0, x: 0, y: 0 }
    const wasRead = (ch: string, b: Box, page: number): boolean => {
      const [x, y, far] = [b.x + b.w / 2, b.y + b.h / 2, Math.min(TILE, b.h * 0.3)]
      const near = Math.min(far, b.w * 0.7)
      for (let ty = Math.floor((y - far) / TILE); ty <= Math.floor((y + far) / TILE); ty++) {
        for (let tx = Math.floor((x - far) / TILE); tx <= Math.floor((x + far) / TILE); tx++) {
          for (const o of lettersRead.get(`${tx},${ty}`) ?? []) {
            if (o.page === page || o.ch !== ch) continue
            const [dx, dy] = [o.box.x + o.box.w / 2 - x, o.box.y + o.box.h / 2 - y]
            const alike = shift.page === page && Math.abs(dx - shift.x) < 0.5 && Math.abs(dy - shift.y) < 0.5
            if (!alike && (Math.abs(dx) >= near || Math.abs(dy) >= far)) continue
            shift = { page, x: dx, y: dy }
            return true
          }
        }
      }
      const key = `${Math.floor(x / TILE)},${Math.floor(y / TILE)}`
      if (!lettersRead.has(key)) lettersRead.set(key, [])
      lettersRead.get(key)!.push({ box: b, ch, page })
      return false
    }
    let tp = 0
    let count = 0
    const styles = new Map<number, FontStyle>()
    const styleOf = (obj: number): FontStyle => {
      let style = styles.get(obj)
      if (!style) styles.set(obj, (style = textStyle(obj)))
      return style
    }
    const fragments: PageLayout['fragments'] = []
    // Text reads upright on screen when it's turned back against the page's own turn (PDFium
    // measures the character's angle the other way round from the page's /Rotate).
    const upright = (-p.rotation * Math.PI) / 2
    type Building = {
      x0: number
      y0: number
      x1: number
      y1: number
      baseline: number
      size: number
      rtl: boolean
      spans: LayoutSpan[]
      /** Whether its last letters are one shape: a ligature. */
      joined: boolean
      lastLeft: number
      lastRight: number
      lastObj: number
      key: string
      invisible: boolean
      angle: number
      rotBase: number
      lastAdvEnd: number
    }
    let frag: Building | null = null
    let pendingSpace = false
    let realSpace = false
    let coveredSpace = false
    const flush = () => {
      if (frag) {
        const last = frag.spans[frag.spans.length - 1]
        if (last) last.text = last.text.trimEnd()
        const spans = frag.spans.filter((s) => s.text)
        if (spans.some((s) => s.text.trim())) {
          fragments.push({
            x: frag.x0,
            y: frag.y0,
            w: frag.x1 - frag.x0,
            h: frag.y1 - frag.y0,
            baseline: frag.baseline,
            size: frag.size,
            rtl: frag.rtl,
            spans,
            ...(frag.invisible ? { invisible: true } : {}),
            ...(frag.angle ? { angle: frag.angle } : {}),
          })
        }
      }
      frag = null
    }
    // Fonts made of pictures (Type 3) can give any size: theirs is from how high their letters are.
    let heights: Map<number, number> | undefined
    // A text object is one color, and set in one size.
    let lookOf = -1
    let color: string | undefined
    let sizeOf = -1
    let setSize = 0
    const drawnSize = (obj: number): number => {
      if (!heights) {
        heights = new Map()
        for (let i = 0; i < count; i++) {
          if (mod.FPDFText_IsGenerated(tp, i) || !mod.FPDFText_GetCharBox(tp, i, ink, ink + 8, ink + 16, ink + 24) || !mod.FPDFText_GetCharOrigin(tp, i, point, point + 8)) continue
          const font = mod.FPDFTextObj_GetFont(mod.FPDFText_GetTextObject(tp, i))
          heights.set(font, Math.max(heights.get(font) ?? 0, getD(ink + 24) - getD(point + 8)))
        }
      }
      return (heights.get(mod.FPDFTextObj_GetFont(obj)) ?? 0) / 0.72
    }
    // Every upright character, for reading the formulas among them (`pdf_docx/math.rs`).
    const glyphs: MathGlyphs | undefined = math ? { fonts: [], chars: [] } : undefined
    const joinedIn = new Map<number, Map<number, string> | undefined>()
    const cutIn = new Map<number, Map<string, CutLigature[]> | undefined>()
    const keyOf = (font: number) => fontKey(fontName((buf, len) => mod.FPDFFont_GetBaseFontName(font, buf, len)))
    /** The ligature a letter really is, which its width tells. */
    const uncut = (i: number, code: number): string => {
      const font = mod.FPDFTextObj_GetFont(mod.FPDFText_GetTextObject(tp, i))
      if (!cutIn.has(font)) cutIn.set(font, font ? cutLigatures.get(keyOf(font)) : undefined)
      const may = cutIn.get(font)?.get(String.fromCharCode(code))
      if (!may || !mod.FPDFText_GetMatrix(tp, i, matrix)) return ''
      const em = mod.FPDFText_GetFontSize(tp, i) * Math.hypot(getF(matrix), getF(matrix + 4))
      if (!(em > 0) || !mod.FPDFText_GetLooseCharBox(tp, i, rect)) return ''
      const width = (getF(rect + 8) - getF(rect)) / em
      const best = may.reduce((a, b) => (Math.abs(b.width - width) < Math.abs(a.width - width) ? b : a))
      // (The box of an f has the end that hangs over what follows in it.)
      const over = width - best.width
      return over > -0.03 && over < (best.text.endsWith('f') ? 0.13 : 0.03) ? best.text : ''
    }
    /** The letters of a ligature that PDFium only knows the code of. */
    const ligatureAt = (i: number, code: number): string => {
      const whole = cutLigatures.size && code > 0x60 && code < 0x7b && !mod.FPDFText_IsGenerated(tp, i) ? uncut(i, code) : ''
      if (whole) return whole
      // (The network that reads formulas has tables of its own.)
      if (!glyphs && code >= 0xf8e6 && code <= 0xf8fe) return TALL_PARTS[code - 0xf8e6]
      // A code of 0 isn't said to be one.
      if ((code !== 0 && mod.FPDFText_HasUnicodeMapError(tp, i) !== 1) || mod.FPDFText_IsGenerated(tp, i)) return ''
      if (!glyphs && code < LARGE_SIGNS.length && /^CMEX\d/.test(styleOf(mod.FPDFText_GetTextObject(tp, i)).name ?? '')) return LARGE_SIGNS[code]
      if (!ligatures.size) return ''
      const font = mod.FPDFTextObj_GetFont(mod.FPDFText_GetTextObject(tp, i))
      if (!joinedIn.has(font)) joinedIn.set(font, font ? ligatures.get(keyOf(font)) : undefined)
      return joinedIn.get(font)?.get(code) ?? ''
    }
    for (const read of textPages) {
      tp = read
      count = mod.FPDFText_CountChars(tp)
      heights = undefined
      pendingSpace = realSpace = coveredSpace = false
      for (let i = 0; i < count; i++) {
        let code = mod.FPDFText_GetUnicode(tp, i)
        // Older math fonts have signs where text has spaces and line ends.
        const sign = !!glyphs && code <= 32 && !mod.FPDFText_IsGenerated(tp, i) && mathFont(textStyle(mod.FPDFText_GetTextObject(tp, i)).name ?? '')
        let low = ''
        if (code >= 0xfe00 && code <= 0xfe0f && (glyphs || styleOf(mod.FPDFText_GetTextObject(tp, i)).math)) continue
        if (glyphs && code >= 0xd800 && code < 0xdc00 && i + 1 < count) {
          const next = mod.FPDFText_GetUnicode(tp, i + 1)
          if (next >= 0xdc00 && next < 0xe000) {
            code = 0x10000 + ((code - 0xd800) << 10) + (next - 0xdc00)
            low = '*'
          }
        }
        const ligated = sign ? '' : ligatureAt(i, code)
        if (sign || ligated) {
          // (Below.)
        } else if (code === 13 || code === 10 || code === 32 || code === 0xa0 || code === 9 || code === 0x3000) {
          const typed = (code === 32 || code === 0xa0 || code === 9 || code === 0x3000) && !mod.FPDFText_IsGenerated(tp, i)
          // Some fonts put a space on the second half of each ligature: `fi` and then `eld`.
          if (typed && frag && (frag as Building).joined && !(frag as Building).angle && mod.FPDFText_GetLooseCharBox(tp, i, rect)) {
            const space = displayBox(p, getF(rect), getF(rect + 12), getF(rect + 8), getF(rect + 4))
            const { lastLeft, lastRight, y0, y1 } = frag as Building
            if (space.x > lastLeft && space.x + space.w < lastRight && space.y < y1 && space.y + space.h > y0) {
              coveredSpace = true
              continue
            }
          }
          pendingSpace = true
          if (typed) realSpace = true
          continue
        }
        // PDFium reports a hyphen that ends a line as 2: a word broken across lines, or a hyphenated one.
        if (!sign && !ligated && (code === 0xfffe || code === 0xfffd || code === 0xfeff || (code < 0x20 && code !== 2) || (code >= 0x7f && code < 0xa0))) continue
        const ch = sign ? '\ufffd' : ligated ? ligated : code === 2 ? '-' : String.fromCodePoint(code)
        if (low) i++
        if (/\s/.test(ch)) {
          pendingSpace = true
          if (!mod.FPDFText_IsGenerated(tp, i)) realSpace = true
          continue
        }
        if (!mod.FPDFText_GetLooseCharBox(tp, i, rect)) continue
        const [l, t, r, b] = [getF(rect), getF(rect + 4), getF(rect + 8), getF(rect + 12)]
        if (!(r > l && t > b)) continue
        const box = displayBox(p, l, b, r, t)
        if (box.x > p.size.width || box.y > p.size.height || box.x + box.w < 0 || box.y + box.h < 0) continue
        let angle = mod.FPDFText_GetCharAngle(tp, i)
        let slant = false
        // PDFium goes by how the letters stand, so slanted ones on a level line look turned to it.
        if (angle > 0.001 && mod.FPDFText_GetMatrix(tp, i, matrix)) {
          const [a, b] = [getF(matrix), getF(matrix + 4)]
          const line = (Math.atan2(-b, a) + 2 * Math.PI) % (2 * Math.PI)
          const off = Math.abs(line - angle)
          if (a || b) {
            slant = Math.min(off, 2 * Math.PI - off) > 0.05
            if (slant) angle = line
          }
        }
        const turn = angle >= 0 ? (((angle - upright) % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI) : 0
        const isUpright = Math.min(turn, 2 * Math.PI - turn) <= 0.2
        let angleDeg = 0
        if (!isUpright) {
          const deg = Math.round((turn * 180) / Math.PI) % 360
          angleDeg = Math.abs(deg - 90) <= 5 ? 90 : Math.abs(deg - 180) <= 5 ? 180 : Math.abs(deg - 270) <= 5 ? 270 : deg
        }
        let ox = box.x
        let oy = box.y + box.h * 0.8
        if (mod.FPDFText_GetCharOrigin(tp, i, point, point + 8)) {
          const pt = internals.convertPagePointToDevicePoint(doc!, p, { x: getD(point), y: getD(point + 8) })
          ox = pt.x
          oy = pt.y
        }
        const baseline = oy
        // Project rotated characters onto their reading axis (cos, sin) and baseline normal (-sin, cos).
        // PDFium's char angle is clockwise in display space: 270 deg (3pi/2) reads upward (-y), 90 deg reads downward (+y).
        let rotBase = 0
        let advStart = 0
        let advEnd = 0
        if (!isUpright) {
          const cos = Math.cos(turn)
          const sin = Math.sin(turn)
          rotBase = -ox * sin + oy * cos
          const c0 = box.x * cos + box.y * sin
          const c1 = (box.x + box.w) * cos + box.y * sin
          const c2 = box.x * cos + (box.y + box.h) * sin
          const c3 = (box.x + box.w) * cos + (box.y + box.h) * sin
          advStart = Math.min(c0, c1, c2, c3)
          advEnd = Math.max(c0, c1, c2, c3)
        }
        // The font's size is set before the text's matrix scales it (Word writes size 1, scaled 12 times).
        const obj = mod.FPDFText_GetTextObject(tp, i)
        if (partly.size && partly.get(obj)?.(box)) continue
        if (textPages.length > 1 && wasRead(ch, box, read)) continue
        if (obj !== sizeOf || !obj) {
          sizeOf = obj
          setSize = mod.FPDFText_GetFontSize(tp, i)
          if (mod.FPDFText_GetMatrix(tp, i, matrix)) {
            const scale = Math.hypot(getF(matrix + 8), getF(matrix + 12))
            if (scale > 0) setSize *= scale
          }
        }
        let size = setSize
        const thick = isUpright ? box.h : Math.abs(Math.sin(turn)) > 0.5 ? box.w : box.h
        let style = styleOf(obj)
        const drawn = size < 2 ? drawnSize(obj) : 0
        if (drawn >= thick * 0.3) size = drawn
        // (The boxes of a math font's signs are as high as its tallest ones.)
        else if (!(size > 0) || (!style.math && (size > thick * 3 || size < thick * 0.4))) size = thick / 1.2
        if (slant && !style.italic) style = { ...style, italic: true }
        if (obj !== lookOf || !obj) {
          lookOf = obj
          color = undefined
          if (!style.invisible && mod.FPDFText_GetFillColor(tp, i, rgba, rgba + 4, rgba + 8, rgba + 12)) {
            const [cr, cg, cb, alpha] = [0, 4, 8, 12].map((o) => mod.pdfium.getValue(rgba + o, 'i32') & 0xff)
            // (See-through text is as light as it looks on paper.)
            const [r, g, b] = [cr, cg, cb].map((v) => Math.round(255 - ((255 - v) * alpha) / 255))
            color = ((1 << 24) | (r << 16) | (g << 8) | b).toString(16).slice(1).toUpperCase()
          }
        }
        let glyph = -1
        if (glyphs && isUpright && !style.invisible && mod.FPDFText_GetCharBox(tp, i, ink, ink + 8, ink + 16, ink + 24)) {
          const [left, right, bottom, top] = [0, 8, 16, 24].map((o) => getD(ink + o))
          const b = displayBox(p, left, bottom, right, top)
          let font = glyphs.fonts.indexOf(style.name ?? '')
          if (font < 0) font = glyphs.fonts.push(style.name ?? '') - 1
          glyph = glyphs.chars.length / 9
          for (const v of [b.x, b.y, b.x + b.w, b.y + b.h, ox, oy, size]) glyphs.chars.push(Math.round(v * 1000) / 1000)
          glyphs.chars.push(code, font)
        }
        const cx = box.x + box.w / 2
        const cy = box.y + box.h / 2
        const link = links.find((k) => cx >= k.box.x && cx <= k.box.x + k.box.w && cy >= k.box.y && cy <= k.box.y + k.box.h)?.url
        const spanKey = `${style.font}|${style.bold}|${style.italic}|${color}|${link}`
        const isRtl = RTL_CHAR.test(ch)
        let joined = false
        if (frag) {
          const f: Building = frag
          const s = Math.max(f.size, size)
          const angleDiff = Math.abs(f.angle - angleDeg)
          const sameAngle = f.angle === angleDeg || (f.angle !== 0 && angleDeg !== 0 && Math.min(angleDiff, 360 - angleDiff) <= 6)
          if (sameAngle && f.invisible === style.invisible) {
            let canJoin = false
            let gap = 0
            let ligature = false
            if (angleDeg === 0) {
              const sameLine = Math.abs(baseline - f.baseline) < 0.35 * s || (cy > f.y0 && cy < f.y1)
              ligature = Math.abs(box.x - f.lastLeft) < box.h * 0.05 && Math.abs(box.x + box.w - f.lastRight) < box.h * 0.05
              const forward = box.x >= f.lastRight - 0.5 * s && box.x - f.lastRight < 0.8 * s
              const backward = box.x + box.w <= f.lastLeft + 0.5 * s && f.lastLeft - (box.x + box.w) < 0.8 * s
              const rtlFlow = f.rtl ? backward || (LTR_CHAR.test(ch) && forward) : forward || (isRtl && backward)
              if (sameLine && (ligature || rtlFlow)) {
                canJoin = true
                gap = ligature ? 0 : backward && (f.rtl || isRtl) ? f.lastLeft - (box.x + box.w) : box.x - f.lastRight
              }
            } else {
              const sameLine = Math.abs(rotBase - f.rotBase) < 0.4 * s
              const forward = advStart >= f.lastAdvEnd - 0.5 * s && advStart - f.lastAdvEnd < 0.9 * s
              if (sameLine && forward) {
                canJoin = true
                gap = advStart - f.lastAdvEnd
              }
            }
            if (canJoin) {
              joined = true
              let span = f.spans[f.spans.length - 1]
              const shifted = angleDeg === 0 && Math.abs(baseline - span.baseline) > 0.15 * s
              if (span.text && (spanKey !== f.key || Math.abs(size - span.size) > 0.25 || shifted)) {
                span = { text: '', x: box.x, w: 0, baseline, size, font: style.font, serif: style.serif, mono: style.mono, bold: style.bold, italic: style.italic, color, link, ...(glyphs ? { g: [] } : {}) }
                f.spans.push(span)
                f.key = spanKey
              }
              const prev = f.spans.length > 1 && !span.text ? f.spans[f.spans.length - 2] : span
              // PDFium inserts synthetic line breaks between characters of rotated text; on rotated
              // fragments, only insert a space for real stream spaces or a geometric word gap.
              const wantSpace = angleDeg === 0 ? pendingSpace || gap > (coveredSpace ? 0.1 : 0.25) * s : realSpace || gap > 0.22 * s
              if (!ligature && wantSpace && !/\s$/.test(prev.text)) {
                span.text = span.text ? `${span.text} ` : ' '
                span.g?.push(-1)
              }
              // (Text drawn twice to look bold is said once. Two letters of one shape, as in `ff`, are both there.)
              if (!ligature || obj === f.lastObj || !span.text.endsWith(ch)) {
                span.text += ch
                for (let n = ligated.length || 1; n > 0; n--) span.g?.push(glyph)
              }
              const right = Math.max(span.x + span.w, box.x + box.w)
              span.x = Math.min(span.x, box.x)
              span.w = right - span.x
              f.x0 = Math.min(f.x0, box.x)
              f.y0 = Math.min(f.y0, box.y)
              f.x1 = Math.max(f.x1, box.x + box.w)
              f.y1 = Math.max(f.y1, box.y + box.h)
              if (size > f.size + 0.25) {
                f.size = size
                f.baseline = baseline
              }
              if (!f.rtl && isRtl && !f.spans.some((sp) => LTR_CHAR.test(sp.text))) f.rtl = true
              f.joined = ligature || ligated.length > 1
              f.lastLeft = box.x
              f.lastRight = box.x + box.w
              f.lastObj = obj
              f.lastAdvEnd = advEnd
            }
          }
        }
        if (!joined) {
          flush()
          frag = {
            x0: box.x,
            y0: box.y,
            x1: box.x + box.w,
            y1: box.y + box.h,
            baseline,
            size,
            rtl: isRtl,
            spans: [{ text: ch, x: box.x, w: box.w, baseline, size, font: style.font, serif: style.serif, mono: style.mono, bold: style.bold, italic: style.italic, color, link, ...(glyphs ? { g: Array(ligated.length || 1).fill(glyph) } : {}) }],
            joined: ligated.length > 1,
            lastLeft: box.x,
            lastRight: box.x + box.w,
            lastObj: obj,
            key: spanKey,
            invisible: style.invisible,
            angle: angleDeg,
            rotBase,
            lastAdvEnd: advEnd,
          }
        }
        pendingSpace = false
        realSpace = false
        coveredSpace = false
      }
      flush()
    }

    // Words drawn unseen are a scan's, read off it, when they're over one: a picture (in strips, or not) of a
    // good part of the page, or a smaller one, such as a receipt, that shows something where they are.
    // Anywhere else they're hidden, and stay so.
    let shown: { pixels: Uint8Array; width: number; height: number; scale: number } | undefined
    const isRead = (box: Box) => {
      const over = fragments.filter((t) => t.invisible && centerIn(box, t))
      if (!over.length) return false
      if (!shown) {
        const scale = Math.min(2, Math.sqrt(1_500_000 / pageArea))
        const { width, height, data } = without(others, () => renderRegion(pc.pagePtr, pageBox, scale))
        shown = { pixels: new Uint8Array(data), width, height, scale }
      }
      const { pixels, width, height, scale } = shown
      // Something dark and something light along most of the words.
      // (Inside the picture: its own edge is no word.)
      const shows = (t: Box) => {
        const [l, r] = [Math.max(0, Math.ceil(Math.max(t.x, box.x + 1.5) * scale)), Math.min(width, Math.floor(Math.min(t.x + t.w, box.x + box.w - 1.5) * scale))]
        const [top, bottom] = [Math.max(0, Math.ceil(Math.max(t.y, box.y + 1.5) * scale)), Math.min(height, Math.floor(Math.min(t.y + t.h, box.y + box.h - 1.5) * scale))]
        const step = Math.max(1, Math.round((bottom - top) * 0.6))
        let [parts, marked] = [0, 0]
        for (let from = l; from < r; from += step) {
          let [least, most] = [255, 0]
          for (let y = top; y < bottom; y++) {
            for (let x = from; x < Math.min(r, from + step); x++) {
              const o = (y * width + x) * 4
              const light = (pixels[o] * 0.3 + pixels[o + 1] * 0.6 + pixels[o + 2] * 0.1) * (pixels[o + 3] / 255) + 255 - pixels[o + 3]
              least = Math.min(least, light)
              most = Math.max(most, light)
            }
          }
          parts++
          if (most - least > 40) marked++
        }
        return marked > parts * 0.5
      }
      return over.filter(shows).length >= over.length * 0.6
    }
    const scans = mergeBoxes(images, 1, (a, b) => ({ box: unionBox(a.box, b.box), scale: a.scale })).filter(({ box }) => box.w * box.h > pageArea * 0.25 || isRead(box))
    for (let i = fragments.length - 1; i >= 0; i--) {
      if (fragments[i].invisible && !scans.some((scan) => centerIn(scan.box, fragments[i]))) fragments.splice(i, 1)
    }
    const fragTextLen = (f: LayoutFragment) => f.spans.reduce((sum, s) => sum + s.text.trim().length, 0)
    const textIn = (box: Box) =>
      fragments.reduce((sum, f) => (centerIn(box, f) ? sum + fragTextLen(f) * f.size * f.size * 0.5 : sum), 0)
    const rectShapes = shapes.filter((s) => !s.curved)
    const looksLikeBarChart = (outer: Box): boolean => {
      const outerArea = outer.w * outer.h
      // Filled rects inside the cluster, ignoring an enclosing frame rect and tiny legend swatches.
      const bars = rectShapes.filter(
        (s) => centerIn(outer, s.box) && s.box.w * s.box.h < outerArea * 0.6 && Math.max(s.box.w, s.box.h) > 14,
      )
      if (bars.length < 3) return false
      // Only genuinely empty rectangles count as bars so shaded table cells with short numbers stay editable text.
      const emptyBars = bars.filter((s) => !fragments.some((f) => centerIn(s.box, f)))
      // Shaded cells with their text in them.
      if (emptyBars.length * 2 < bars.length) return false
      if (emptyBars.length < 3) return false
      // Vertical bars share a baseline (bottom edge) and vary in height; horizontal bars share a left edge and vary in width.
      const hasAlignedVarying = (anchor: (b: Box) => number, length: (b: Box) => number) => {
        for (const seed of emptyBars) {
          const base = anchor(seed.box)
          const aligned = emptyBars.filter((b) => Math.abs(anchor(b.box) - base) <= 3)
          if (aligned.length < 3) continue
          const lens = aligned.map((b) => length(b.box))
          if (Math.max(...lens) / Math.max(1, Math.min(...lens)) > 1.15) return true
        }
        return false
      }
      return hasAlignedVarying((b) => b.y + b.h, (b) => b.h) || hasAlignedVarying((b) => b.x, (b) => b.w)
    }
    // A chart has an axis: numbers in line, with nothing written beside them, that go up evenly as they
    // go along, or bars. Its labels are part of it. (Prices, dates and numbered lines aren't that.)
    const numberOf = (t: LayoutFragment) => {
      const text = t.spans.map((sp) => sp.text).join('').trim()
      return !t.angle && /^[$€£+−-]?\d[\d.,]*\s?%?$/.test(text) ? Number(text.replace('−', '-').replace(/[^\d.-]/g, '')) : NaN
    }
    const isEven = (points: [number, number][]) => {
      points.sort((a, b) => a[0] - b[0])
      const steps = points.slice(1).map(([at, v], i) => (v - points[i][1]) / Math.max(0.1, at - points[i][0]))
      return steps.some((step, i) => i > 0 && step !== 0 && Math.abs(steps[i - 1] / step - 1) < 0.1)
    }
    /** Whether numbers at even steps from 0 run along a side of something. A table's years and totals don't start there. */
    const hasAxis = (box: Box) => {
      const near = fragments.filter((t) => !t.angle && overlaps(box, t, Math.max(10, t.size * 2.5)))
      const numbers = near.filter((t) => !Number.isNaN(numberOf(t)))
      // (A table's numbers have words beside them, or are in shaded cells.)
      const inCell = (t: LayoutFragment) =>
        near.some((o) => Number.isNaN(numberOf(o)) && Math.abs(o.baseline - t.baseline) < t.size * 0.5) ||
        rectShapes.some((s) => s.box.w * s.box.h < box.w * box.h * 0.6 && centerIn(s.box, t))
      return numbers.some((t) => {
        if (numberOf(t) !== 0) return false
        const scale = (line: [number, number][]) => {
          line.sort((a, b) => a[0] - b[0])
          const steps = line.slice(1).map(([at, v], n) => [at - line[n][0], v - line[n][1]])
          return steps.length >= 3 && steps[0][1] !== 0 && steps.every(([by, v]) => Math.abs(v / steps[0][1] - 1) < 0.01 && Math.abs(by / steps[0][0] - 1) < 0.15)
        }
        const down = numbers.filter((o) => Math.abs(o.x + o.w - t.x - t.w) < 3)
        const across = numbers.filter((o) => Math.abs(o.baseline - t.baseline) < t.size * 0.5)
        const isScale = (line: LayoutFragment[], at: (o: LayoutFragment) => number) => scale(line.map((o) => [at(o), numberOf(o)])) && !line.some(inCell)
        return isScale(down, (o) => o.baseline) || isScale(across, (o) => o.x + o.w / 2)
      })
    }
    type Drawing = { box: Box; count: number; blocks: number }
    const gathered = (parts: Drawing[], gap: number) =>
      mergeBoxes(parts, gap, (a, b) => ({ box: unionBox(a.box, b.box), count: a.count + b.count, blocks: a.blocks + b.blocks }))
    const drawnParts: Drawing[] = shapes.map(({ box, curved, parts }) => ({ box, count: curved ? 1 : 0, blocks: curved ? 0 : parts }))
    const isFigure = (f: Drawing) => {
      const area = f.box.w * f.box.h
      if (area > pageArea * 0.6 || textIn(f.box) >= area * 0.15) return false
      const inner = fragments.filter((t) => centerIn(f.box, t))
      const innerChars = inner.reduce((sum, t) => sum + fragTextLen(t), 0)
      if (f.count >= 1) {
        // A rounded callout box enclosing body prose stays editable text, not a picture.
        // (Two lines in a chart can be as few, but don't go round all of it.)
        if (f.count <= 2 && innerChars >= 25 && roundedBoxes.some((b) => centerIn(f.box, b) && b.w * b.h > area * 0.7)) return false
        return area >= 400
      }
      if (f.blocks < 3 || area < 2500) return false
      // A bar chart whose axis ticks or data labels line up like a table is still a chart when its
      // bars are empty varying-length rectangles; a shaded table has its text inside its shaded cells.
      if (looksLikeBarChart(f.box) || hasAxis(f.box)) return true
      const cells = rectShapes.filter((s) => centerIn(f.box, s.box))
      if (cells.length && cells.filter((s) => fragments.some((t) => centerIn(s.box, t))).length * 2 > cells.length) return false
      return !isGrid(inner.filter((t) => !t.angle))
    }
    // Lines join a chart's bars to its axes; on their own they make no drawing.
    const lines: Drawing[] = rules.map((box) => ({ box, count: 0, blocks: 0 }))
    const figuresIn = (parts: Drawing[]) => gathered(parts, 8).filter(isFigure)
    let figures: Drawing[] = []
    // Too big for a figure, or too full of words: a line along the page can be all that joins it to the rest. What's
    // drawn in no figure goes behind the page's words, or nothing would show it.
    const leftOver: Drawing[] = []
    const isRounded = (box: Box) => roundedBoxes.some((b) => b.x === box.x && b.y === box.y && b.w === box.w)
    const curved: Drawing[] = shapes.filter((s) => s.curved && !isRounded(s.box)).map(({ box }) => ({ box, count: 1, blocks: 0 }))
    for (const c of gathered([...drawnParts, ...lines], 8)) {
      if (isFigure(c)) {
        figures.push(c)
        continue
      }
      const inside = (d: Drawing) => centerIn(c.box, d.box)
      const curves = curved.filter(inside)
      if (!curves.length) continue
      const short = lines.filter((l) => l.box.w < p.size.width * 0.6 && l.box.h < p.size.height * 0.6)
      const found = figuresIn([...drawnParts, ...short].filter(inside))
      figures.push(...found)
      const rest = curves.filter((d) => !found.some((f) => centerIn(f.box, d.box)))
      leftOver.push(...gathered(rest, 8).filter((d) => d.box.w * d.box.h >= 400))
    }
    const isChart = (box: Box) => {
      if (looksLikeBarChart(box) || hasAxis(box)) return true
      const near = fragments.filter((t) => !t.angle && overlaps(box, t, Math.max(10, t.size * 2.5)))
      const beside = (a: LayoutFragment, b: LayoutFragment) => Math.abs(a.baseline - b.baseline) < a.size * 0.5
      const words = near.filter((t) => Number.isNaN(numberOf(t)))
      const numbers = near.filter((t) => !Number.isNaN(numberOf(t)) && !words.some((w) => beside(t, w)))
      return numbers.some((t) => {
        const down = numbers.filter((o) => Math.abs(o.x + o.w - t.x - t.w) < 3 || Math.abs(o.x - t.x) < 3)
        const across = numbers.filter((o) => beside(t, o))
        return isEven(down.map((o) => [o.baseline, numberOf(o)])) || isEven(across.map((o) => [o.x + o.w / 2, numberOf(o)]))
      })
    }
    // A shape or two behind some words is no drawing with labels: it's drawn without the words, which stay text.
    const isBackdrop = (f: (typeof figures)[number]) =>
      f.count + f.blocks <= 3 && f.box.w * f.box.h > pageArea * 0.1 && fragments.some((t) => overlaps(f.box, t, Math.max(10, t.size * 2.5))) && !isChart(f.box)
    const backdrops = [...figures.filter(isBackdrop), ...leftOver]
    figures = figures.filter((f) => !backdrops.includes(f))
    // Rounded callout boxes that were not taken as figures stay as editable shaded/bordered boxes.
    for (const rb of roundedBoxes) {
      if ([...figures, ...backdrops].some((f) => !leftOver.includes(f) && overlaps(f.box, rb))) continue
      const innerChars = fragments.filter((t) => centerIn(rb, t)).reduce((sum, t) => sum + fragTextLen(t), 0)
      if (innerChars >= 10) boxes.push(rb)
    }
    // A chart's tick labels, rotated axis titles and legend sit just outside its lines: short text
    // and legend swatches close by are part of it. Headings (larger than body text) aren't labels.
    const sizes = fragments.map((t) => t.size).sort((a, b) => a - b)
    const bodySize = sizes[Math.floor(sizes.length / 2)] ?? 12
    // A figure is never most of a page that has text: that would be a picture of the page.
    const fits = (box: Box) => box.w * box.h <= pageArea * 0.6 || !fragments.some((t) => centerIn(box, t))
    for (const f of figures) {
      if (f.box.w * f.box.h < 4000) continue
      for (let pass = 0; pass < 2; pass++) {
        const lines = f.box
        for (const t of fragments) {
          const text = t.spans.reduce((all, sp) => all + sp.text, '').trim()
          if (text.length <= 28 && t.size <= bodySize * 1.15 && overlaps(lines, t, Math.max(10, t.size * 2.5)) && fits(unionBox(f.box, t))) {
            f.box = unionBox(f.box, t)
          }
        }
        for (const s of rectShapes) {
          if (s.box.w <= 18 && s.box.h <= 18 && overlaps(lines, s.box, 20)) {
            f.box = unionBox(f.box, s.box)
          }
        }
      }
    }
    // Pictures drawn in strips, or overlapping, are one picture; one inside a drawing is part of it.
    let pictures = mergeBoxes(images, 1, (a, b) => ({ box: unionBox(a.box, b.box), scale: Math.max(a.scale, b.scale) }))
    const inFigures: typeof pictures = []
    pictures = pictures.filter((pic) => {
      const figure = figures.findIndex((f) => overlaps(f.box, pic.box))
      if (figure === -1) return true
      // What's behind the page isn't part of a drawing on it, or the page's text would be too.
      const both = unionBox(figures[figure].box, pic.box)
      if (!fits(both) || textIn(both) >= both.w * both.h * 0.15) return true
      figures[figure] = { ...figures[figure], box: unionBox(figures[figure].box, pic.box) }
      inFigures.push(pic)
      return false
    })
    // Those that would grow to that together stay apart, and the text between them stays text.
    const together = mergeBoxes(figures, 0, (a, b) => ({ box: unionBox(a.box, b.box), count: a.count + b.count, blocks: a.blocks + b.blocks }))
    if (together.every((f) => fits(f.box))) figures = together
    const inRows = mergeFigureRows(figures, fragments, pageArea)
    if (inRows.every((f) => fits(f.box))) figures = inRows
    figures = figures.filter((f) => fits(f.box))
    // However many drawings share a page, most of its words aren't labels: then they're all text, and
    // the drawings go behind them without theirs. (But for charts and what's on them.)
    const charts = figures.filter((f) => isChart(f.box))
    const drawings = figures.filter((f) => !charts.includes(f))
    const loose = fragments.filter((t) => !t.invisible && !charts.some((f) => centerIn(f.box, t)))
    const held = loose.filter((t) => drawings.some((f) => centerIn(f.box, t)))
    const letters = (all: LayoutFragment[]) => all.reduce((sum, t) => sum + fragTextLen(t), 0)
    if (letters(held) * 2 > letters(loose) && drawings.reduce((sum, f) => sum + f.box.w * f.box.h, 0) > pageArea * 0.25) {
      backdrops.push(...drawings)
      figures = charts
      // Backdrops are drawn without photos, so those in them are pictures of their own again.
      const within = (all: Drawing[], pic: { box: Box }) => all.some((f) => centerIn(f.box, pic.box))
      pictures.push(...inFigures.filter((pic) => within(drawings, pic) && !within(charts, pic)))
      // Their lines and boxes are in the picture of them.
      const drawnThere = (b: Box) => drawings.some((f) => centerIn(f.box, b))
      for (const list of [rules, boxes]) for (let i = list.length - 1; i >= 0; i--) if (drawnThere(list[i])) list.splice(i, 1)
    }

    const out: LayoutPicture[] = []
    if (withPictures) {
      const clipToPage = (b: Box): Box => {
        const x = Math.max(0, b.x)
        const y = Math.max(0, b.y)
        return { x, y, w: Math.min(p.size.width, b.x + b.w) - x, h: Math.min(p.size.height, b.y + b.h) - y }
      }
      const scaleFor = (b: Box, want: number) => Math.max(0.25, Math.min(want, Math.sqrt(MAX_PICTURE_PIXELS / Math.max(1, b.w * b.h))))
      if (figures.length || backdrops.length) {
        // No picture has words in it: a drawing's labels are text over it.
        // (But for one that has words over hidden ones, and on a page with forms nested too deep to tell all of its
        // words: there they stay in it.)
        const isBare = (f: { box: Box }) => !tooDeep && ![...muddled, ...blank].some((b) => overlaps(f.box, b))
        const drawFigure = (f: { box: Box }, bare: boolean) => {
          const box = clipToPage(f.box)
          if (box.w >= 2 && box.h >= 2) out.push({ box, figure: true, bare, ...renderRegion(pc.pagePtr, box, scaleFor(box, 2)) })
        }
        for (const f of figures) if (!isBare(f)) drawFigure(f, false)
        for (const obj of texts) mod.FPDFPageObj_SetIsActive(obj, false)
        try {
          for (const f of figures) if (isBare(f)) drawFigure(f, true)
          // (Photos are pictures of their own, and can have words in them that are text here.)
          for (const obj of photos) mod.FPDFPageObj_SetIsActive(obj, false)
          for (const f of backdrops) {
            const box = clipToPage(f.box)
            if (box.w < 2 || box.h < 2) continue
            out.push({ box, figure: false, behind: true, ...renderRegion(pc.pagePtr, box, scaleFor(box, 2)) })
          }
        } finally {
          for (const obj of [...texts, ...photos]) mod.FPDFPageObj_SetIsActive(obj, true)
        }
      }
      if (pictures.length) {
        // Draw only the pictures: the text over them is converted as text.
        for (const obj of others) mod.FPDFPageObj_SetIsActive(obj, false)
        try {
          for (const pic of pictures) {
            const box = clipToPage(pic.box)
            if (box.w < 2 || box.h < 2) continue
            out.push({ box, figure: false, ...renderRegion(pc.pagePtr, box, scaleFor(box, pic.scale)) })
          }
        } finally {
          for (const obj of others) mod.FPDFPageObj_SetIsActive(obj, true)
        }
      }
    }
    if (withPictures && drawnAlone.length) {
      const scaleOf = (b: Box) => Math.max(0.25, Math.min(2, Math.sqrt(MAX_PICTURE_PIXELS / (b.w * b.h))))
      const onPage = (b: Box): Box => {
        const [x, y] = [Math.max(0, b.x), Math.max(0, b.y)]
        return { x, y, w: Math.max(0.5, Math.min(p.size.width, b.x + b.w) - x), h: Math.max(0.5, Math.min(p.size.height, b.y + b.h) - y) }
      }
      // Those that touch are one drawing, so what one hides of another stays hidden.
      const isUnder = (a: Annot) => a.type === PdfAnnotationSubtype.HIGHLIGHT && !covers.has(a)
      let groups: { box: Box; under: boolean; ids: string[] }[] = []
      for (const a of drawnAlone) {
        const group = { box: onPage(a.box), under: isUnder(a), ids: [a.id] }
        for (let again = true; again; ) {
          const touching = groups.filter((g) => g.under === group.under && overlaps(g.box, group.box))
          again = touching.length > 0
          if (!again) break
          groups = groups.filter((g) => !touching.includes(g))
          group.box = touching.reduce((box, g) => unionBox(box, g.box), group.box)
          group.ids = [...touching.flatMap((g) => g.ids), ...group.ids]
        }
        groups.push(group)
      }
      // A page with hundreds has the rest in one.
      const rest = groups.splice(200)
      if (rest.length) groups.push({ box: pageBox, under: false, ids: rest.flatMap((g) => g.ids) })
      const order = new Map(drawnAlone.map((a, i) => [a.id, i]))
      for (const { box, under, ids } of groups) {
        const drawing = renderMarks(p, pc.pagePtr, ids.sort((a, b) => order.get(a)! - order.get(b)!), box, scaleOf(box))
        if (drawing) out.push({ box, figure: false, mark: under ? 'under' : 'over', ...drawing })
      }
    }
    return { width: p.size.width, height: p.size.height, fragments, pictures: out, rules, boxes, paint, glyphs, ...(fields.length ? { fields } : {}), ...(notes.length ? { notes } : {}) }
  } finally {
    for (const read of ownTexts) mod.FPDFText_ClosePage(read)
    free(ink)
    free(rect)
    free(point)
    free(rgba)
    free(matrix)
    pc.release()
  }
}

// ── Annotations and forms

const fieldKind: Record<number, Field['kind']> = {
  [PDF_FORM_FIELD_TYPE.TEXTFIELD]: 'text',
  [PDF_FORM_FIELD_TYPE.CHECKBOX]: 'checkbox',
  [PDF_FORM_FIELD_TYPE.RADIOBUTTON]: 'radio',
  [PDF_FORM_FIELD_TYPE.COMBOBOX]: 'combo',
  [PDF_FORM_FIELD_TYPE.LISTBOX]: 'list',
  [PDF_FORM_FIELD_TYPE.PUSHBUTTON]: 'button',
  [PDF_FORM_FIELD_TYPE.SIGNATURE]: 'signature',
}

/** The page a link or bookmark leads to, and how high on it, in PDF space. */
function destination(target: PdfLinkTarget | undefined): { index: number; y: number | undefined } | null {
  const dest = target?.type === 'destination' ? target.destination : target?.type === 'action' && target.action.type === PdfActionType.Goto ? target.action.destination : null
  return dest && { index: dest.pageIndex, y: dest.zoom.mode === PdfZoomMode.XYZ ? dest.zoom.params.y : undefined }
}

function linkTarget(target: PdfLinkTarget | undefined): Annot['link'] | undefined {
  if (!target) return undefined
  const dest = destination(target)
  if (dest) return { page: dest.index, y: topFromPdfY(dest.index, dest.y) }
  if (target.type === 'action' && target.action.type === PdfActionType.URI) return { url: target.action.uri }
  return undefined
}

/** Destinations give a y in PDF space (from the bottom); turn it into display points from the top. */
function topFromPdfY(index: number, y: number | undefined) {
  const p = doc?.pages[index]
  if (!p || y === undefined || y === null || !Number.isFinite(y)) return undefined
  const point = internals.convertPagePointToDevicePoint(doc!, p, { x: 0, y })
  return p.rotation % 2 === 0 ? Math.max(0, point.y) : undefined
}

/**
 * Where an annotation shows on its page. The engine turns only the top left corner of its box with
 * the page, which is right just for one that stays upright (`noRotate`).
 */
function shownBox(p: PdfPageObject, { x, y, w, h }: Box, noRotate: boolean): Box {
  const turns = noRotate ? 0 : p.rotation & 3
  if (turns === 1) return { x: x - h, y, w: h, h: w }
  if (turns === 2) return { x: x - w, y: y - h, w, h }
  if (turns === 3) return { x, y: y - w, w: h, h: w }
  return { x, y, w, h }
}

/** A page's annotations as the engine reads them, each with a name of its own on the page. */
async function readAnnotations(key: number): Promise<PdfAnnotationObject[]> {
  // The engine's reader doesn't go through acquirePage, which this does.
  nameMarks(key)
  const p = page(key)
  const list = await task(engine.getPageAnnotations(doc!, p))
  for (const a of list) {
    a.rect = toRect(shownBox(p, toBox(a.rect), !!a.flags?.includes('noRotate')))
  }
  return list
}

async function annotations(key: number): Promise<Annot[]> {
  const list = await readAnnotations(key)
  const marks = pageMarks(key)
  const out: Annot[] = []
  let at = 0
  for (const raw of list) {
    const a: Annot = { id: raw.id, type: raw.type, box: toBox(raw.rect), raw }
    if (raw.type !== PdfAnnotationSubtype.LINK && raw.type !== PdfAnnotationSubtype.WIDGET) {
      // Both lists are in the page's order.
      while (at < marks.length && marks[at].id !== raw.id) at++
      const mark = marks[at++]
      if (mark?.removed) continue
      a.num = mark?.num
      // Names are only unique on a page: one that a mark on another page has could be this page's too.
      if (raw.inReplyToId) raw.inReplyToId = marks.find((m) => m.num && m.num === mark?.to)?.id
      // The engine reads every date as UTC.
      if (mark?.modified) raw.modified = mark.modified
    }
    if (raw.type === PdfAnnotationSubtype.LINK) {
      a.link = linkTarget((raw as { target?: PdfLinkTarget }).target)
      if (!a.link) continue
    } else if (raw.type === PdfAnnotationSubtype.WIDGET) {
      const w = raw as PdfWidgetAnnoObject
      const f = w.field
      const options = 'options' in f ? f.options : []
      a.field = {
        kind: fieldKind[f.type] ?? 'other',
        name: f.name,
        value: f.value ?? '',
        checked: f.type === PDF_FORM_FIELD_TYPE.CHECKBOX || f.type === PDF_FORM_FIELD_TYPE.RADIOBUTTON ? !!f.value && f.value !== 'Off' && f.value === w.exportValue : false,
        readOnly: !!(f.flag & PDF_FORM_FIELD_FLAG.READONLY) || !!w.flags?.includes('readOnly'),
        multiline: !!(f.flag & PDF_FORM_FIELD_FLAG.TEXT_MULTIPLINE),
        password: !!(f.flag & PDF_FORM_FIELD_FLAG.TEXT_PASSWORD),
        maxLength: 'maxLen' in f && f.maxLen ? f.maxLen : undefined,
        multiple: f.type === PDF_FORM_FIELD_TYPE.LISTBOX && !!(f.flag & PDF_FORM_FIELD_FLAG.CHOICE_MULTL_SELECT),
        fontSize: w.fontSize,
        options: options.map((o) => ({ label: o.label, selected: o.isSelected })),
      }
    }
    out.push(a)
  }
  textTurns(key, out)
  // A file-attachment mark's file, found by the mark's /NM (its id).
  const fileMarks = out.filter((a) => a.type === PdfAnnotationSubtype.FILEATTACHMENT)
  if (fileMarks.length) {
    const byId = new Map(fileMarks.map((a) => [a.id, a]))
    const pc = ctx().acquirePage(page(key).index)
    try {
      eachFileMark(pc.pagePtr, (annot, att, nth) => {
        const a = byId.get(annotString(annot, 'NM'))
        if (a) a.file = { key, nth, ...fileFacts(att) }
      })
    } finally {
      pc.release()
    }
  }
  return out
}

/** Sets which way the text of a page's text fields runs: with the page, unless the field turns its drawing (/MK /R). */
function textTurns(key: number, annots: Annot[]) {
  const fields = new Map(annots.flatMap((a) => (a.field?.kind === 'text' ? [[a.id, a.field] as const] : [])))
  if (!fields.size) return
  const p = page(key)
  const pc = ctx().acquirePage(p.index)
  const matrix = scratch(24)
  try {
    for (let i = mod.FPDFPage_GetAnnotCount(pc.pagePtr) - 1; i >= 0; i--) {
      const annot = mod.FPDFPage_GetAnnot(pc.pagePtr, i)
      if (!annot) continue
      const field = mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET ? fields.get(annotString(annot, 'NM')) : undefined
      if (field) {
        const [a, b] = mod.EPDFAnnot_GetAPMatrix(annot, AppearanceMode.Normal, matrix) ? [getF(matrix), getF(matrix + 4)] : [1, 0]
        const back = Math.round(Math.atan2(b, a) / (Math.PI / 2))
        const turns = mod.FPDFAnnot_GetFlags(annot) & ANNOT_NO_ROTATE ? 0 : p.rotation
        field.turns = (turns - back + 4) & 3
      }
      mod.FPDFPage_CloseAnnot(annot)
    }
  } finally {
    free(matrix)
    pc.release()
  }
}

/** A UTF-16 string PDFium writes into a buffer and returns the byte length of, like a field's name. */
function wide(read: (buf: number, len: number) => number): string {
  const len = read(0, 0)
  if (len <= 2) return ''
  const buf = scratch(len)
  try {
    read(buf, len)
    return mod.pdfium.UTF16ToString(buf)
  } finally {
    free(buf)
  }
}

/**
 * An annotation's string entry, or '' when it has none. Unlike `wide`, PDFium's length here
 * leaves out the terminating zero, as the annotation reader expects.
 */
function annotString(annot: number, key: string): string {
  const len = mod.FPDFAnnot_GetStringValue(annot, key, 0, 0)
  if (!len) return ''
  const bytes = (len + 1) * 2
  const buf = scratch(bytes)
  try {
    mod.FPDFAnnot_GetStringValue(annot, key, buf, bytes)
    return mod.pdfium.UTF16ToString(buf)
  } finally {
    free(buf)
  }
}

/** A check box or radio button's own "on" value, which the field's value names when it's picked. */
function exportValue(annot: number): string {
  const len = mod.EPDFAnnot_GetButtonExportValue(annot, 0, 0)
  if (!len) return ''
  const bytes = (len + 1) * 2
  const buf = scratch(bytes)
  try {
    mod.EPDFAnnot_GetButtonExportValue(annot, buf, bytes)
    return mod.pdfium.UTF16ToString(buf)
  } finally {
    free(buf)
  }
}

/** The annotation flag that makes a widget read-only, whatever its field says. */
const ANNOT_READ_ONLY = 64
/** The one that keeps an annotation upright, from its top left corner, when its page is turned. */
const ANNOT_NO_ROTATE = 16

/** An annotation's box as `annotations` gives it, with `rect` 16 bytes of scratch. */
function annotBox(p: PdfPageObject, annot: number, rect: number): Box {
  const [l, t, r, b] = mod.EPDFAnnot_GetRect(annot, rect) ? [getF(rect), getF(rect + 4), getF(rect + 8), getF(rect + 12)] : [0, 0, 0, 0]
  const { x, y } = internals.convertPagePointToDevicePoint(doc!, p, { x: l, y: t })
  return shownBox(p, { x, y, w: Math.abs(r - l), h: Math.abs(t - b) }, !!(mod.FPDFAnnot_GetFlags(annot) & ANNOT_NO_ROTATE))
}

/**
 * The page's fillable fields, read straight from its widgets: the same answer `annotations`
 * gives the Form section (see PdfEditor), without reading every annotation's appearance, colors
 * and text, and without copying them to the editor. `formHandle` gives a form environment for
 * the document, which reading a page's fields needs: opening one reads the whole form, so a
 * batch of pages shares one.
 */
function pageFormFields(key: number, formHandle: () => number): FormFieldState[] {
  const p = page(key)
  const pc = ctx().acquirePage(p.index)
  let loaded = false
  const out: FormFieldState[] = []
  const rect = scratch(16)
  try {
    const count = mod.FPDFPage_GetAnnotCount(pc.pagePtr)
    for (let i = 0; i < count; i++) {
      const annot = mod.FPDFPage_GetAnnot(pc.pagePtr, i)
      if (!annot) continue
      try {
        if (mod.FPDFAnnot_GetSubtype(annot) !== PdfAnnotationSubtype.WIDGET) continue
        const h = formHandle()
        let type = mod.FPDFAnnot_GetFormFieldType(h, annot)
        // The form knows the fields its /AcroForm lists. One it doesn't, it finds once the page is
        // loaded into it, which costs more, so only then.
        if (type <= 0 && !loaded) {
          mod.FORM_OnAfterLoadPage(pc.pagePtr, h)
          loaded = true
          type = mod.FPDFAnnot_GetFormFieldType(h, annot)
        }
        const kind = fieldKind[type] ?? 'other'
        if (kind === 'button' || kind === 'other' || kind === 'signature') continue
        if (mod.FPDFAnnot_GetFormFieldFlags(h, annot) & PDF_FORM_FIELD_FLAG.READONLY || mod.FPDFAnnot_GetFlags(annot) & ANNOT_READ_ONLY) continue
        let filled: boolean
        if (kind === 'combo' || kind === 'list') {
          filled = false
          for (let o = mod.FPDFAnnot_GetOptionCount(h, annot) - 1; o >= 0 && !filled; o--) filled = !!mod.FPDFAnnot_IsOptionSelected(h, annot, o)
        } else {
          const value = wide((buf, len) => mod.EPDFAnnot_GetFormFieldRawValue(h, annot, buf, len))
          filled = kind === 'text' ? !!value.trim() : !!value && value !== 'Off' && value === exportValue(annot)
        }
        // An unnamed widget is its own group. Reading its annotations gives it an id (/NM) when it
        // has none, so a new one never matches another's.
        const group = wide((buf, len) => mod.FPDFAnnot_GetFormFieldName(h, annot, buf, len)) || annotString(annot, 'NM') || `\0${key}:${i}`
        out.push({ group, filled, box: annotBox(p, annot, rect) })
      } finally {
        mod.FPDFPage_CloseAnnot(annot)
      }
    }
  } finally {
    if (loaded) mod.FORM_OnBeforeClosePage(pc.pagePtr, formHandle())
    free(rect)
    pc.release()
  }
  return out
}

/**
 * How long one batch of form fields may keep the worker. Shorter than BATCH_BUDGET_MS: the Form
 * section counts while the first pages draw, at the priority of their text.
 */
const FORM_BUDGET_MS = 10

/** Form fields on the first of `keys`, and on as many after it as fit in FORM_BUDGET_MS. */
function formFields(keys: number[]): FormFieldState[][] {
  const started = performance.now()
  const out: FormFieldState[][] = []
  // Opened when a page first has a widget.
  const env = { info: 0, handle: 0 }
  const formHandle = () => {
    if (!env.handle) {
      env.info = mod.PDFiumExt_OpenFormFillInfo()
      env.handle = mod.PDFiumExt_InitFormFillEnvironment(ctx().docPtr, env.info)
    }
    return env.handle
  }
  try {
    for (const key of keys) {
      if (out.length && performance.now() - started > FORM_BUDGET_MS) break
      out.push(pageFormFields(key, formHandle))
    }
  } finally {
    if (env.handle) {
      mod.PDFiumExt_ExitFormFillEnvironment(env.handle)
      mod.PDFiumExt_CloseFormFillInfo(env.info)
    }
  }
  return out
}

/** Stamps read back from PDFium carry `name: -1`; writing that back wipes the stamp's image. */
function clean(annot: PdfAnnotationObject, index: number): PdfAnnotationObject {
  const a = { ...annot, pageIndex: index } as PdfAnnotationObject & { name?: unknown; icon?: unknown }
  if (typeof a.name !== 'string') delete a.name
  if (typeof a.icon !== 'string') delete a.icon
  return a
}

/** New marks print. Without the flag, printing and the flattened copy leave them out. */
function printable(annot: PdfAnnotationObject): PdfAnnotationObject {
  return annot.flags ? annot : { ...annot, flags: ['print'] }
}

/** The size a drawing is made at, before `turn` (its /Matrix) turns it to fill a box that shows at `size`. */
function unturnedSize(p: PdfPageObject, { width, height }: Rect['size'], turn: number[] | undefined): Rect['size'] {
  const sideways = (turn?.[0] === 0) !== (p.rotation % 2 === 1)
  return sideways ? { width: height, height: width } : { width, height }
}

/**
 * Writes a picture or text box whose drawing is turned (`turn`, its /Matrix) in its box. The engine
 * draws a picture outside its box on a turned page, and fits either to a new box as if its drawing
 * weren't turned. So `write` has it do that on an upright page, and the mark gets its box and its
 * turn after.
 */
async function writeTurned(p: PdfPageObject, annot: PdfAnnotationObject, turn: number[], write: (p: PdfPageObject, annot: PdfAnnotationObject) => Promise<unknown>): Promise<string> {
  const upright = { origin: annot.rect.origin, size: unturnedSize(p, annot.rect.size, turn) }
  const made = await write({ ...p, rotation: 0 }, { ...annot, rect: upright })
  const id = typeof made === 'string' ? made : annot.id
  withAnnot(p, id, (a) => {
    internals.setPageAnnoRect(doc!, p, a, annot.rect)
    setMatrix(a, turn)
  })
  return id
}

function withAnnot<T>(p: PdfPageObject, id: string, fn: (annot: number) => T): T | undefined {
  const pc = ctx().acquirePage(p.index)
  const annot = internals.getAnnotationByName(pc.pagePtr, id)
  try {
    return annot ? fn(annot) : undefined
  } finally {
    if (annot) mod.FPDFPage_CloseAnnot(annot)
    pc.release()
  }
}

/** Leaves a mark's drawing unturned, for writeTurned to turn again. Returns how it was turned, if it was. */
function unturn(annot: number): number[] | undefined {
  const m = scratch(24)
  try {
    if (!mod.EPDFAnnot_GetAPMatrix(annot, AppearanceMode.Normal, m)) return undefined
    const turn = Object.values(TURNS).find((t) => t.slice(0, 4).every((v, i) => Math.abs(v - getF(m + i * 4)) < 0.001))
    if (turn) setMatrix(annot, [1, 0, 0, 1, 0, 0])
    return turn
  } finally {
    free(m)
  }
}

/** Marks written with the way their drawing is turned kept. A callout's line would turn with its text. */
const turnable = (annot: PdfAnnotationObject) => annot.type === PdfAnnotationSubtype.STAMP || (annot.type === PdfAnnotationSubtype.FREETEXT && !annot.calloutLine)

/** The engine turns the box it writes with the page, also for a mark that stays upright: that one's, turned back first. */
const upright = (p: PdfPageObject, annot: PdfAnnotationObject): PdfAnnotationObject => (annot.flags?.includes('noRotate') ? { ...annot, rect: toRect(shownBox(p, toBox(annot.rect), false)) } : annot)

async function createAnnotation(key: number, annot: PdfAnnotationObject, image: ArrayBuffer | null) {
  const p = page(key)
  annot = upright(p, annot)
  forgetPage(key)
  if (image) picturesAdded = true
  const write = (p: PdfPageObject, a: PdfAnnotationObject) => task(engine.createPageAnnotation(doc!, p, printable(clean(a, p.index)), (image ? { data: image } : undefined) as never))
  const turn = image || annot.type === PdfAnnotationSubtype.FREETEXT ? TURNS[p.rotation & 3] : undefined
  const id = await (turn ? writeTurned(p, annot, turn, write) : write(p, annot))
  noteFreeText(key, annot, id as string, turn)
  return id
}

// ── Text PDFium has no font for

/** Letters outside Windows-1252, which PDFium's own fonts and the standard ones in other readers don't have. */
const NEEDS_FONT = /[^\t\n\r\x20-\x7e\xa0-\xff€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ]/u

/** Annotations waiting for `drawText`, by page and id (a page's copy has the same ids): their last edit, how the drawing is turned, and the form field's object number (an inserted form can have fields of the same names). */
const awaitingText = new Map<`${number} ${string}`, { token: number; matrix: number[] | null; field?: number }>()
/** What the request being answered left undrawn; goes out with its response. */
let undrawnNow: UndrawnText[] = []

const TURNS: Record<number, number[]> = { 1: [0, 1, -1, 0, 0, 0], 2: [-1, 0, 0, -1, 0, 0], 3: [0, -1, 1, 0, 0, 0] }

/** The part of a text box its font (PdfStandardFont) says. */
function fontOf(font: number | undefined): Pick<TextBox, 'family' | 'bold' | 'italic'> {
  const f = font !== undefined && font >= 0 && font < 12 ? font : 4 /* Helvetica */
  const style = f % 4
  return { family: f < 4 ? 'Courier New' : f < 8 ? 'Arial' : 'Times New Roman', bold: style === 1 || style === 2, italic: style >= 2 }
}

function leaveUndrawn(key: number, id: string, box: TextBox, matrix: number[] | null, field?: number) {
  const token = nextToken++
  awaitingText.set(`${key} ${id}`, { token, matrix, field })
  undrawnNow.push({ key, id, token, box })
}

function noteFreeText(key: number, annot: PdfAnnotationObject, id: string, turn: number[] | undefined) {
  if (annot.type !== PdfAnnotationSubtype.FREETEXT) return
  awaitingText.delete(`${key} ${id}`)
  if (!NEEDS_FONT.test(annot.contents)) return
  const opacity = Math.round(255 * Math.min(1, Math.max(0, annot.opacity ?? 1)))
  const { strokeColor, strokeWidth } = annot as { strokeColor?: string; strokeWidth?: number }
  const box: TextBox = {
    ...fontOf(annot.fontFamily),
    text: annot.contents,
    // As its text runs, whichever way the page is turned.
    ...unturnedSize(page(key), annot.rect.size, turn),
    size: annot.fontSize || 12,
    color: `${annot.fontColor || '#000000'}${opacity.toString(16).padStart(2, '0')}`,
    align: annot.textAlign ?? 0,
    middle: annot.verticalAlign === 1,
    wrap: true,
    // The box was measured on the page in another font, which can be a good deal narrower.
    shrink: true,
    pad: 0,
    background: annot.color ?? annot.backgroundColor,
    border: strokeColor,
    borderWidth: strokeWidth,
  }
  leaveUndrawn(key, id, box, turn ?? null)
}

/**
 * The keys of the pages a field shows on, the edited one first. PDFium draws a new answer only where
 * it was typed, so this also has it draw the field's other places again. An inserted field's other
 * pages, which its form doesn't know, fillEverywhere has drawn.
 */
function fieldPages(key: number, id: string): number[] {
  const pages = [key, ...insertedPagesOf(key, id)]
  const pc = ctx().acquirePage(indexOf(key))
  const form = openForm(pc.pagePtr)
  const edited = internals.getAnnotationByName(pc.pagePtr, id)
  try {
    if (!edited || mod.FPDFAnnot_GetFormControlCount(form.handle, edited) < 2) return pages
    const field = mod.EPDFAnnot_GetFormFieldObjectNumber(form.handle, edited)
    const button = [PDF_FORM_FIELD_TYPE.CHECKBOX, PDF_FORM_FIELD_TYPE.RADIOBUTTON].includes(mod.FPDFAnnot_GetFormFieldType(form.handle, edited))
    const { docPtr } = ctx()
    for (const p of doc!.pages) {
      const at = info(p).key
      for (let i = mod.EPDFPage_GetAnnotCountRaw(docPtr, p.index) - 1; i >= 0; i--) {
        const annot = mod.EPDFPage_GetAnnotRaw(docPtr, p.index, i)
        if (!annot) continue
        if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET && mod.EPDFAnnot_GetFormFieldObjectNumber(form.handle, annot) === field) {
          if (!pages.includes(at)) pages.push(at)
          // A button only switches between the drawings it has.
          if (!button) mod.EPDFAnnot_GenerateFormFieldAP(annot)
        }
        mod.FPDFPage_CloseAnnot(annot)
      }
    }
    // A save needn't draw them once more.
    if (!button) toRedraw.delete(field)
    return pages
  } finally {
    if (edited) mod.FPDFPage_CloseAnnot(edited)
    form.close()
    pc.release()
  }
}

/** PDFium's fields hold 16 bits a character, so an emoji typed into one comes out as another character. */
function setFieldValue(key: number, id: string, text: string) {
  const pc = ctx().acquirePage(page(key).index)
  const form = openForm(pc.pagePtr)
  const bytes = 2 * (text.length + 1)
  const buf = scratch(bytes)
  try {
    const a = internals.getAnnotationByName(pc.pagePtr, id)
    if (!a) return
    mod.pdfium.stringToUTF16(text, buf, bytes)
    mod.EPDFAnnot_SetFormFieldValue(form.handle, a, buf)
    mod.FPDFPage_CloseAnnot(a)
  } finally {
    free(buf)
    form.close()
    pc.release()
  }
}

/** What a text field holds. */
function fieldValue(key: number, id: string): string {
  const pc = ctx().acquirePage(indexOf(key))
  const form = openForm(pc.pagePtr)
  const a = internals.getAnnotationByName(pc.pagePtr, id)
  try {
    return a ? wide((buf, len) => mod.FPDFAnnot_GetFormFieldValue(form.handle, a, buf, len)) : ''
  } finally {
    if (a) mod.FPDFPage_CloseAnnot(a)
    form.close()
    pc.release()
  }
}

/**
 * `annot` as it's called now: one the page's list had written in it has another name once a save made
 * it an object. `was` is how the page has it, when it's to change.
 */
async function asNamed(key: number, annot: PdfAnnotationObject, was = annot): Promise<PdfAnnotationObject> {
  const pc = ctx().acquirePage(indexOf(key))
  const found = internals.getAnnotationByName(pc.pagePtr, annot.id)
  if (found) mod.FPDFPage_CloseAnnot(found)
  pc.release()
  if (found || !annot.id.startsWith(GIVEN_NAME)) return annot
  const { field, rect } = was as PdfWidgetAnnoObject
  const same = (await readAnnotations(key)).filter((a) => {
    const at = a.rect
    return a.type === was.type && (a as PdfWidgetAnnoObject).field?.name === field?.name && (a.contents ?? '') === (was.contents ?? '')
      && Math.abs(at.origin.x - rect.origin.x) + Math.abs(at.origin.y - rect.origin.y) + Math.abs(at.size.width - rect.size.width) + Math.abs(at.size.height - rect.size.height) < 0.01
  })
  return same.length === 1 ? { ...annot, id: same[0].id } : annot
}

/**
 * After setField: draw a field's new answer everywhere it shows. Returns the keys of those pages.
 * It's apart from setField so that an answer counts as soon as it's in, whatever happens to its drawing.
 */
async function drawField(key: number, annot: PdfAnnotationObject): Promise<number[]> {
  const { id, field } = (await asNamed(key, annot)) as PdfWidgetAnnoObject
  const pages = fieldPages(key, id)
  pages.forEach(forgetPage)
  const list = field.type === PDF_FORM_FIELD_TYPE.LISTBOX
  const typed = field.type === PDF_FORM_FIELD_TYPE.TEXTFIELD
  const choices = field.type === PDF_FORM_FIELD_TYPE.COMBOBOX || list ? field.options : []
  if (!typed && !NEEDS_FONT.test(choices.map((o) => o.label).join(''))) return pages
  // PDFium draws dots for a password.
  if (typed && (field.flag & PDF_FORM_FIELD_FLAG.TEXT_PASSWORD || !NEEDS_FONT.test(fieldValue(key, id)))) return pages
  const num = fieldState(key, id).field
  const widgets: { key: number; widget: PdfWidgetAnnoObject }[] = []
  for (const at of pages) {
    for (const widget of await readAnnotations(at)) {
      if (widget.type === PdfAnnotationSubtype.WIDGET && (widget.id === id || (field.name && widget.field.name === field.name))) widgets.push({ key: at, widget })
    }
  }
  for (const { key: at, widget } of widgets) {
    const f = widget.field
    const options = f.type === PDF_FORM_FIELD_TYPE.COMBOBOX || f.type === PDF_FORM_FIELD_TYPE.LISTBOX ? f.options : []
    const text = list ? options.map((o) => o.label).join('\n') : typed ? f.value : (options.find((o) => o.isSelected)?.label ?? '')
    awaitingText.delete(`${at} ${widget.id}`)
    if (!NEEDS_FONT.test(text)) continue
    const pc = ctx().acquirePage(page(at).index)
    const a = internals.getAnnotationByName(pc.pagePtr, widget.id)
    const buf = scratch(24)
    try {
      if (!a || !mod.EPDFAnnot_GetRect(a, buf)) continue
      const [w, h] = [Math.abs(getF(buf + 8) - getF(buf)), Math.abs(getF(buf + 12) - getF(buf + 4))]
      const align = mod.FPDFAnnot_GetNumberValue(a, 'Q', buf) ? getF(buf) : 0
      // PDFium turned its own drawing as the field asks (/MK /R): turn this one the same way.
      const m = mod.EPDFAnnot_GetAPMatrix(a, AppearanceMode.Normal, buf) ? [0, 4, 8, 12].map((o) => Math.round(getF(buf + o))) : [1, 0, 0, 1]
      const quarter = m[0] === 0
      const multiline = !!(typed && f.flag & PDF_FORM_FIELD_FLAG.TEXT_MULTIPLINE)
      const box: TextBox = {
        ...fontOf(widget.fontFamily),
        text,
        width: quarter ? h : w,
        height: quarter ? w : h,
        size: widget.fontSize,
        color: widget.fontColor || '#000000',
        align,
        middle: !multiline && !list,
        wrap: multiline,
        pad: 2,
        comb: f.type === PDF_FORM_FIELD_TYPE.TEXTFIELD && f.flag & PDF_FORM_FIELD_FLAG.TEXT_COMB && f.maxLen ? f.maxLen : undefined,
        selected: list ? options.flatMap((o, i) => (o.isSelected ? [i] : [])) : undefined,
        background: widget.color,
        border: widget.strokeColor,
        borderWidth: mod.FPDFAnnot_HasKey(a, 'BS') ? widget.strokeWidth : mod.FPDFAnnot_GetBorder(a, buf, buf + 4, buf + 8) ? getF(buf + 8) : 1,
      }
      leaveUndrawn(at, widget.id, box, m[0] === 1 ? null : [...m, 0, 0], num)
    } finally {
      free(buf)
      if (a) mod.FPDFPage_CloseAnnot(a)
      pc.release()
    }
  }
  return pages
}

/** Turns an annotation's drawing within its box. */
function setMatrix(annot: number, matrix: number[]) {
  const m = scratch(24)
  matrix.forEach((v, i) => mod.pdfium.setValue(m + i * 4, v, 'float'))
  mod.EPDFAnnot_SetAPMatrix(annot, AppearanceMode.Normal, m)
  free(m)
}

function drawText(drawings: TextDrawing[]) {
  for (const { key, id, token, pdf } of drawings) {
    const waiting = awaitingText.get(`${key} ${id}`)
    if (waiting?.token !== token || !byKey.has(key)) continue
    awaitingText.delete(`${key} ${id}`)
    const pc = ctx().acquirePage(indexOf(key))
    const annot = internals.getAnnotationByName(pc.pagePtr, id)
    try {
      if (!annot) continue
      if (!internals.setAppearanceFromPdf(ctx().docPtr, annot, pdf)) throw new Error('Couldn’t draw the text')
      if (waiting.matrix) setMatrix(annot, waiting.matrix)
      if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET) {
        const form = openForm(pc.pagePtr)
        try {
          ownDrawings.set(mod.EPDFAnnot_GetObjectNumber(annot), mod.EPDFAnnot_GetFormFieldObjectNumber(form.handle, annot))
        } finally {
          form.close()
        }
      }
    } finally {
      if (annot) mod.FPDFPage_CloseAnnot(annot)
      pc.release()
    }
    forgetPage(key)
  }
}

async function updateAnnotation(key: number, annot: PdfAnnotationObject, was?: PdfAnnotationObject) {
  if (was) annot = await asNamed(key, annot, was)
  const p = page(key)
  annot = upright(p, annot)
  forgetPage(key)
  // The engine writes the whole mark as the editor last read it. Its comment may have changed since.
  const words = annot.type === PdfAnnotationSubtype.FREETEXT ? null : markWords(key, annot.id)
  // It also looks for what a reply answers on this page only, and takes the link out without it.
  const parent = withMarks(key, (marks) => mod.FPDFAnnot_GetLinkedAnnot(marks.find((m) => m.id === annot.id)?.annot ?? 0, 'IRT'))
  let turn: number[] | undefined
  try {
    const write = (p: PdfPageObject, a: PdfAnnotationObject) => task(engine.updatePageAnnotation(doc!, p, clean({ ...a, inReplyToId: undefined }, p.index)))
    turn = turnable(annot) ? withAnnot(p, annot.id, unturn) : undefined
    await (turn ? writeTurned(p, annot, turn, write) : write(p, annot))
    if (parent) withMarks(key, (marks) => mod.EPDFAnnot_SetLinkedAnnot(findMark(marks, { id: annot.id }).annot, 'IRT', parent))
  } finally {
    if (parent) mod.FPDFPage_CloseAnnot(parent)
  }
  if (words) markWords(key, annot.id, words)
  keepDrawing(key, annot.id)
  noteFreeText(key, annot, annot.id, turn)
}

async function removeAnnotation(key: number, annot: PdfAnnotationObject) {
  const p = page(key)
  forgetPage(key)
  // Images can't be rebuilt from the annotation object, so keep their drawing for undo.
  let appearance: ArrayBuffer | null = null
  const turn = turnable(annot) ? withAnnot(p, annot.id, unturn) : undefined
  if (annot.type === PdfAnnotationSubtype.STAMP) {
    appearance = await internals
      .exportAnnotationAppearanceAsPdf(doc!, p, annot)
      .toPromise()
      .catch(() => null)
  }
  await task(engine.removePageAnnotation(doc!, p, annot))
  const token = nextToken++
  removedAnnots.set(token, { page: key, annot, appearance, turn })
  return token
}

async function restoreAnnotation(token: number) {
  const saved = removedAnnots.get(token)
  if (!saved) throw new Error('Nothing to restore')
  removedAnnots.delete(token)
  forgetPage(saved.page)
  const p = page(saved.page)
  if (saved.appearance) picturesAdded = true
  const write = (p: PdfPageObject, a: PdfAnnotationObject) => task(engine.createPageAnnotation(doc!, p, printable(clean(a, p.index)), (saved.appearance ? { appearance: saved.appearance } : undefined) as never))
  const id = await (saved.turn ? writeTurned(p, saved.annot, saved.turn, write) : write(p, saved.annot))
  noteFreeText(saved.page, saved.annot, id as string, saved.turn)
  return id
}

// ── Comments

/**
 * The editor names an annotation by its /NM, but many files leave that out or use one twice on a
 * page. Those get a name of their own in the open document before the page's annotations are read
 * (nameMarks; the engine's reader would give one to those without). This is what each was called
 * before, by the name it was given. The names are made from what's in the file, so they're the same
 * when it's opened again: the editor still has them after the engine was stopped for a while
 * (PdfEngine.suspend). What's written to a file has the old names (ownNames), so
 * looking at a page doesn't change the annotations on it.
 */
const givenNames = new Map<string, string | undefined>()
/** The places of the annotations each page's list has written out in it, by key, as the page was before PDFium made them objects. */
const writtenIn = new Map<number, Set<number>>()
/** The keys of the pages whose annotations have been named. */
const namedPages = new Set<number>()
/** Those among them with a name in givenNames, their own or one a reply on them refers to. */
const givenPages = new Set<number>()
/** A mark was removed since the file was opened, so what's written goes through dropRemoved. */
let marksRemoved = false

/** Calls `fn` with the mark a reply names, which can be on another page. */
function withParent<T>(annot: number, fn: (parent: number) => T): T | undefined {
  const parent = mod.FPDFAnnot_HasKey(annot, 'IRT') ? mod.FPDFAnnot_GetLinkedAnnot(annot, 'IRT') : 0
  if (!parent) return undefined
  try {
    return fn(parent)
  } finally {
    mod.FPDFPage_CloseAnnot(parent)
  }
}

function nameMarks(key: number) {
  if (namedPages.has(key)) return
  // Where watchPages looks at a page before PDFium draws on it.
  ctx().acquirePage(indexOf(key)).release()
  namedPages.add(key)
  const rename = (annot: number, was: string | undefined, place?: number) => {
    // PDFium gives those written in the page's list a number that depends on what was shown first.
    const num = place !== undefined && writtenIn.get(key)?.has(place) ? 0 : mod.EPDFAnnot_GetObjectNumber(annot)
    const name = `${GIVEN_NAME}${num || `${key} ${place}`}`
    setAnnotString(annot, 'NM', name)
    givenNames.set(name, was)
    givenPages.add(key)
  }
  const { docPtr } = ctx()
  const seen = new Set<string>()
  const index = indexOf(key)
  for (let i = 0, n = mod.EPDFPage_GetAnnotCountRaw(docPtr, index); i < n; i++) {
    const annot = mod.EPDFPage_GetAnnotRaw(docPtr, index, i)
    if (!annot) continue
    const name = annotString(annot, 'NM')
    if (!name || seen.has(name)) rename(annot, mod.FPDFAnnot_HasKey(annot, 'NM') ? name : undefined, i)
    // From a reply on another page.
    if (givenNames.has(name)) givenPages.add(key)
    seen.add(name)
    withParent(annot, (parent) => {
      if (!annotString(parent, 'NM')) rename(parent, undefined)
    })
    mod.FPDFPage_CloseAnnot(annot)
  }
}

/** Copies the document or some of its pages with the names its annotations came with. */
function ownNames<T>(copy: () => T): T {
  if (!givenNames.size) return copy()
  const { docPtr } = ctx()
  /** The annotations whose names are off, kept open: a copy can put pages in, so where they are can change. */
  const taken: [annot: number, name: string][] = []
  /** Whether the name came off, so `annot` stays open. */
  const takeOff = (annot: number) => {
    const name = annotString(annot, 'NM')
    if (!givenNames.has(name)) return false
    setAnnotString(annot, 'NM', givenNames.get(name))
    taken.push([annot, name])
    return true
  }
  try {
    for (const key of givenPages) {
      const index = byKey.get(key)
      if (index === undefined) continue
      for (let i = mod.EPDFPage_GetAnnotCountRaw(docPtr, index) - 1; i >= 0; i--) {
        const annot = mod.EPDFPage_GetAnnotRaw(docPtr, index, i)
        if (!annot) continue
        const parent = mod.FPDFAnnot_HasKey(annot, 'IRT') ? mod.FPDFAnnot_GetLinkedAnnot(annot, 'IRT') : 0
        if (parent && !takeOff(parent)) mod.FPDFPage_CloseAnnot(parent)
        if (!takeOff(annot)) mod.FPDFPage_CloseAnnot(annot)
      }
    }
    return copy()
  } finally {
    for (const [annot, name] of taken) {
      setAnnotString(annot, 'NM', name)
      mod.FPDFPage_CloseAnnot(annot)
    }
  }
}

/** The open document's bytes for a file: without the marks that were removed. */
function writtenDocument(): Uint8Array {
  const bytes = ownNames(() => saveDocument(ctx().docPtr))
  if (marksRemoved) dropRemoved(bytes)
  return copies.place(fieldsRestored ? adoptFields(bytes) : bytes, onPages)
}

/** Set an annotation's string entry, or take the entry out. */
function setAnnotString(annot: number, key: string, value: string | undefined) {
  if (value === undefined) {
    if (mod.FPDFAnnot_HasKey(annot, key)) mod.EPDFAnnot_SetLinkedAnnot(annot, key, 0)
    return
  }
  const bytes = 2 * (value.length + 1)
  const buf = scratch(bytes)
  try {
    mod.pdfium.stringToUTF16(value, buf, bytes)
    if (!mod.FPDFAnnot_SetStringValue(annot, key, buf)) throw new Error('Couldn’t change that comment.')
  } finally {
    free(buf)
  }
}

/** The object number of the annotation `key` refers to, or 0. */
function linkedNum(annot: number, key: string): number {
  const to = mod.FPDFAnnot_GetLinkedAnnot(annot, key)
  if (!to) return 0
  const num = mod.EPDFAnnot_GetObjectNumber(to)
  mod.FPDFPage_CloseAnnot(to)
  return num
}

interface PageMark extends MarkRef {
  num: number
  annot: number
  type: number
  removed: boolean
}

/** PDFium makes the annotations kept in a page's list itself objects, with numbers, once a form is shown the page. With `onlyFields`, when a field with one above it is among them. */
function numberMarks(index: number, docPtr = ctx().docPtr, onlyFields = false) {
  let found = false
  for (let i = mod.EPDFPage_GetAnnotCountRaw(docPtr, index) - 1; i >= 0 && !found; i--) {
    const annot = mod.EPDFPage_GetAnnotRaw(docPtr, index, i)
    if (!annot) continue
    found = !mod.EPDFAnnot_GetObjectNumber(annot) && (!onlyFields || (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET && mod.FPDFAnnot_HasKey(annot, 'Parent')))
    mod.FPDFPage_CloseAnnot(annot)
  }
  if (!found) return
  // The open document's pages are looked at before PDFium draws on them (watchPages).
  const own = docPtr === ctx().docPtr ? ctx().acquirePage(index) : null
  const pagePtr = own?.pagePtr ?? mod.FPDF_LoadPage(docPtr, index)
  if (!pagePtr) return
  openForm(pagePtr, docPtr).close()
  if (own) own.release()
  else mod.FPDF_ClosePage(pagePtr)
}

/** Do something with a page's marks (its annotations but links and form fields), in order, while they're open. */
function withMarks<T>(key: number, fn: (marks: PageMark[], pagePtr: number) => T): T {
  const pc = ctx().acquirePage(indexOf(key))
  const marks: PageMark[] = []
  try {
    numberMarks(indexOf(key))
    for (let i = 0, n = mod.FPDFPage_GetAnnotCount(pc.pagePtr); i < n; i++) {
      const annot = mod.FPDFPage_GetAnnot(pc.pagePtr, i)
      if (!annot) continue
      const type = mod.FPDFAnnot_GetSubtype(annot)
      if (type === PdfAnnotationSubtype.LINK || type === PdfAnnotationSubtype.WIDGET) mod.FPDFPage_CloseAnnot(annot)
      else marks.push({ annot, type, id: annotString(annot, 'NM'), num: mod.EPDFAnnot_GetObjectNumber(annot), removed: mod.FPDFAnnot_HasKey(annot, REMOVED) })
    }
    return fn(marks, pc.pagePtr)
  } finally {
    for (const { annot } of marks) mod.FPDFPage_CloseAnnot(annot)
    pc.release()
  }
}

const pageMarks = (key: number) =>
  withMarks(key, (marks) => marks.map(({ id, num, removed, annot }) => ({ id, num, removed, to: mod.FPDFAnnot_HasKey(annot, 'IRT') ? linkedNum(annot, 'IRT') : 0, modified: readPdfDate(annotString(annot, 'M')) })))

function findMark(marks: PageMark[], ref: MarkRef, removed = false): PageMark {
  const same = marks.filter((m) => m.id === ref.id && m.removed === removed)
  // One the page's list had written in it has another name once a save made it an object.
  const mark = same.find((m) => m.num === ref.num) ?? same[0] ?? marks.find((m) => ref.num && m.num === ref.num && m.removed === removed)
  if (!mark) throw new Error('That comment isn’t in the PDF any more.')
  return mark
}

/** What a mark says and who wrote it when, as the file has it. With `put`, set that. */
function markWords(key: number, id: string, put?: Record<string, string | undefined>): Record<string, string | undefined> | null {
  return withMarks(key, (marks) => {
    const mark = marks.find((m) => m.id === id && !m.removed)
    if (!mark) return null
    if (put) for (const [k, v] of Object.entries(put)) setAnnotString(mark.annot, k, v)
    return Object.fromEntries(['Contents', 'RC', 'T', 'Subj', 'M', 'CreationDate'].map((k) => [k, mod.FPDFAnnot_HasKey(mark.annot, k) ? annotString(mark.annot, k) : undefined]))
  })
}

function setNote(key: number, ref: MarkRef, text: NoteText): NoteText {
  return withMarks(key, (marks) => {
    const { annot } = findMark(marks, ref)
    const entry = (k: string) => (mod.FPDFAnnot_HasKey(annot, k) ? annotString(annot, k) : undefined)
    const before: NoteText = { contents: entry('Contents'), modified: entry('M'), rich: entry('RC') }
    setAnnotString(annot, 'Contents', text.contents)
    setAnnotString(annot, 'M', text.modified)
    setAnnotString(annot, 'RC', text.rich)
    return before
  })
}

/** How big a reply's box and its popup are, in points: other readers' usual sizes. */
const REPLY_SIZE = 20
const POPUP_SIZE = { w: 180, h: 120 }
/** Prints, and keeps its size and stays upright however the page is zoomed and turned: what other readers give notes. */
const NOTE_FLAGS = 4 | 8 | 16

function setSides(annot: number, sides: number[]) {
  const rect = scratch(16)
  sides.forEach((v, i) => mod.pdfium.setValue(rect + i * 4, v, 'float'))
  mod.FPDFAnnot_SetRect(annot, rect)
  free(rect)
}

/** Who wrote a comment, when, and what it says. */
function writeNote(annot: number, note: NewReply) {
  setAnnotString(annot, 'T', note.author)
  setAnnotString(annot, 'Contents', note.contents)
  setAnnotString(annot, 'CreationDate', note.date)
  setAnnotString(annot, 'M', note.date)
}

/** The window other readers open a comment in: beside the page, level with its mark, where they put them too. */
function addPopup(pagePtr: number, annot: number) {
  const popup = mod.EPDFPage_CreateAnnot(pagePtr, PdfAnnotationSubtype.POPUP)
  if (!popup) return
  const rect = scratch(16)
  try {
    mod.EPDFAnnot_SetLinkedAnnot(popup, 'Parent', annot)
    mod.EPDFAnnot_SetLinkedAnnot(annot, 'Popup', popup)
    mod.FPDFAnnot_SetFlags(popup, NOTE_FLAGS)
    mod.FPDFAnnot_GetRect(annot, rect)
    const [left, top] = [getF(rect), getF(rect + 4)]
    const right = mod.FPDF_GetPageBoundingBox(pagePtr, rect) ? getF(rect + 8) : left + REPLY_SIZE
    setSides(popup, [right, top, right + POPUP_SIZE.w, top - POPUP_SIZE.h])
  } finally {
    free(rect)
    mod.FPDFPage_CloseAnnot(popup)
  }
}

async function addComment(key: number, annot: PdfAnnotationObject, note: NewReply): Promise<MarkRef> {
  await createAnnotation(key, { ...annot, id: note.id }, null)
  return withMarks(key, (marks, pagePtr) => {
    const { annot: mark, num } = findMark(marks, { id: note.id })
    try {
      writeNote(mark, note)
      if (note.contents) addPopup(pagePtr, mark)
    } catch (err) {
      mod.FPDFPage_RemoveAnnot(pagePtr, mod.FPDFPage_GetAnnotIndex(pagePtr, mark))
      throw err
    }
    return { id: note.id, num }
  })
}

/**
 * Add a reply the way other readers write one: a note that names the mark it replies to, with a
 * popup. Its drawing is empty, so no second icon covers the mark in readers that draw replies.
 */
function addReply(key: number, to: MarkRef, reply: NewReply): MarkRef {
  return withMarks(key, (marks, pagePtr) => {
    const parent = findMark(marks, to)
    const annot = mod.EPDFPage_CreateAnnot(pagePtr, PdfAnnotationSubtype.TEXT)
    if (!annot) throw new Error('Couldn’t add the reply.')
    const rect = scratch(16)
    try {
      setAnnotString(annot, 'NM', reply.id)
      if (!mod.EPDFAnnot_SetLinkedAnnot(annot, 'IRT', parent.annot)) throw new Error('Couldn’t add the reply.')
      mod.EPDFAnnot_SetReplyType(annot, PdfAnnotationReplyType.Reply)
      writeNote(annot, reply)
      mod.EPDFAnnot_SetName(annot, PdfAnnotationName.Comment)
      mod.FPDFAnnot_SetFlags(annot, NOTE_FLAGS)
      // The yellow other readers list notes in. It has to go before the drawing.
      mod.FPDFAnnot_SetColor(annot, 0, 255, 209, 0, 255)
      mod.FPDFAnnot_GetRect(parent.annot, rect)
      const [left, top] = [getF(rect), getF(rect + 4)]
      setSides(annot, [left, top, left + REPLY_SIZE, top - REPLY_SIZE])
      mod.pdfium.setValue(rect, 0, 'i16')
      mod.FPDFAnnot_SetAP(annot, AppearanceMode.Normal, rect)
      addPopup(pagePtr, annot)
      return { id: reply.id, num: mod.EPDFAnnot_GetObjectNumber(annot) }
    } catch (err) {
      mod.FPDFPage_RemoveAnnot(pagePtr, mod.FPDFPage_GetAnnotIndex(pagePtr, annot))
      throw err
    } finally {
      free(rect)
      mod.FPDFPage_CloseAnnot(annot)
    }
  })
}

function removeMarks(key: number, refs: MarkRef[]): RemovedMarks {
  forgetPage(key)
  return withMarks(key, (marks) => {
    const gone = new Set(refs.map((ref) => findMark(marks, ref)))
    const nums = new Set([...gone].map((m) => m.num).filter(Boolean))
    // Some files link a mark and its popup only one way.
    const popups = new Set([...gone].map((m) => linkedNum(m.annot, 'Popup')).filter(Boolean))
    const byNum = new Map(marks.filter((m) => m.num).map((m) => [m.num, m]))
    const moved: RemovedMarks['moved'] = []
    for (const m of marks) {
      if (m.removed || gone.has(m)) continue
      if (m.type === PdfAnnotationSubtype.POPUP) {
        if (popups.has(m.num) || nums.has(linkedNum(m.annot, 'Parent'))) gone.add(m)
        continue
      }
      const was = byNum.get(linkedNum(m.annot, 'IRT'))
      if (!was || !gone.has(was)) continue
      let to: PageMark | undefined = was
      for (let depth = 0; to && gone.has(to) && depth < 256; depth++) to = byNum.get(linkedNum(to.annot, 'IRT'))
      mod.EPDFAnnot_SetLinkedAnnot(m.annot, 'IRT', to && !gone.has(to) ? to.annot : 0)
      moved.push({ mark: { id: m.id, num: m.num }, to: { id: was.id, num: was.num } })
    }
    for (const { annot } of gone) {
      const flags = mod.FPDFAnnot_GetFlags(annot)
      setAnnotString(annot, REMOVED, mod.FPDFAnnot_HasKey(annot, 'F') ? String(flags) : '')
      mod.FPDFAnnot_SetFlags(annot, flags | PdfAnnotationFlags.HIDDEN)
    }
    marksRemoved = true
    return { marks: [...gone].map(({ id, num }) => ({ id, num })), moved }
  })
}

function restoreMarks(key: number, removed: RemovedMarks): void {
  forgetPage(key)
  withMarks(key, (marks) => {
    for (const ref of removed.marks) {
      const mark = findMark(marks, ref, true)
      const flags = annotString(mark.annot, REMOVED)
      if (flags) mod.FPDFAnnot_SetFlags(mark.annot, Number(flags))
      else setAnnotString(mark.annot, 'F', undefined)
      setAnnotString(mark.annot, REMOVED, undefined)
      mark.removed = false
    }
    for (const { mark, to } of removed.moved) mod.EPDFAnnot_SetLinkedAnnot(findMark(marks, mark).annot, 'IRT', findMark(marks, to).annot)
  })
}

// ── Filling in forms

/** What a form field holds, to tell whether an edit changed it: its value, and which of its buttons or options is picked. And its object number, and in how many places PDFium's form knows it shows. */
function fieldState(key: number, id: string): { state: string; value: string; field: number; places: number } {
  const pc = ctx().acquirePage(indexOf(key))
  const annot = internals.getAnnotationByName(pc.pagePtr, id)
  try {
    if (!annot) return { state: '', value: '', field: 0, places: 0 }
    return pc.withFormHandle((form) => {
      const picked = [mod.FPDFAnnot_IsChecked(form, annot)]
      for (let i = mod.FPDFAnnot_GetOptionCount(form, annot) - 1; i >= 0; i--) picked.push(mod.FPDFAnnot_IsOptionSelected(form, annot, i))
      const value = wide((buf, len) => mod.EPDFAnnot_GetFormFieldRawValue(form, annot, buf, len))
      return { state: `${picked.map(Number)} ${value}`, value, field: mod.EPDFAnnot_GetFormFieldObjectNumber(form, annot), places: mod.FPDFAnnot_GetFormControlCount(form, annot) }
    })
  } finally {
    if (annot) mod.FPDFPage_CloseAnnot(annot)
    pc.release()
  }
}

type FieldValue = { kind: 'text'; text: string } | { kind: 'checked'; checked: boolean } | { kind: 'selection'; index: number; isSelected: boolean }

/** The other pages an inserted field is on, if the widget `id` on page `key` belongs to one (see insertedParents). */
function insertedPagesOf(key: number, id: string): number[] {
  if (!insertedFieldPages.size) return []
  const pc = ctx().acquirePage(indexOf(key))
  const annot = internals.getAnnotationByName(pc.pagePtr, id)
  try {
    const pages = annot ? insertedFieldPages.get(insertedField(annot)) : undefined
    return pages ? [...pages].filter((k) => k !== key && byKey.has(k)) : []
  } finally {
    if (annot) mod.FPDFPage_CloseAnnot(annot)
    pc.release()
  }
}

/**
 * Fill in a field as the engine does, but in a form shown every page in `others` too, so the
 * answer reaches the field's widgets there, drawn as on this page. For a field PDFium's form only
 * finds on the pages it has been shown (see insertedParents).
 */
function fillEverywhere(key: number, id: string, v: FieldValue, others: number[]) {
  const info = mod.PDFiumExt_OpenFormFillInfo()
  const form = mod.PDFiumExt_InitFormFillEnvironment(ctx().docPtr, info)
  const shown = [key, ...others].map((k) => {
    const pc = ctx().acquirePage(indexOf(k))
    mod.FORM_OnAfterLoadPage(pc.pagePtr, form)
    return pc
  })
  const pagePtr = shown[0].pagePtr
  const annot = internals.getAnnotationByName(pagePtr, id)
  try {
    if (!annot || !mod.FORM_SetFocusedAnnot(form, annot)) throw new Error('Couldn’t fill in that field')
    if (v.kind === 'text') {
      if (mod.FORM_SelectAllText(form, pagePtr)) {
        const length = 2 * (v.text.length + 1)
        const text = scratch(length)
        mod.pdfium.stringToUTF16(v.text, text, length)
        mod.FORM_ReplaceSelection(form, pagePtr, text)
        free(text)
      }
    } else if (v.kind === 'selection') mod.FORM_SetIndexSelected(form, pagePtr, v.index, v.isSelected)
    // Return toggles a check box or picks a radio button, as a click does.
    else if (!!mod.FPDFAnnot_IsChecked(form, annot) !== v.checked) mod.FORM_OnChar(form, pagePtr, 13, 0)
    mod.FORM_ForceToKillFocus(form)
  } finally {
    if (annot) mod.FPDFPage_CloseAnnot(annot)
    for (const pc of shown) {
      mod.FORM_OnBeforeClosePage(pc.pagePtr, form)
      pc.release()
    }
    mod.PDFiumExt_ExitFormFillEnvironment(form)
    mod.PDFiumExt_CloseFormFillInfo(info)
  }
}

/**
 * Fill in a form field. Returns false if that didn't change it, as picking a radio button again doesn't,
 * and otherwise whether it's drawn: 'undrawn' when it needs `drawField`, because it shows in more
 * places or has letters PDFium has no font for.
 */
async function setField(key: number, annot: PdfAnnotationObject, value: { text: string } | { checked: boolean } | { option: number; selected?: boolean }): Promise<false | 'drawn' | 'undrawn'> {
  annot = await asNamed(key, annot)
  forgetPage(key)
  const v: FieldValue = 'text' in value ? { kind: 'text', text: value.text } : 'checked' in value ? { kind: 'checked', checked: value.checked } : { kind: 'selection', index: value.option, isSelected: value.selected ?? true }
  const before = fieldState(key, annot.id)
  // PDFium draws the button again even when it's already so, over the form's own drawing.
  if ('checked' in value && before.state.startsWith(value.checked ? '1' : '0')) return false
  // Nor is an answer it already has put in again: that would clear the drawing Writan made of it.
  if ('text' in value && value.text === before.value) return false
  const others = insertedPagesOf(key, annot.id)
  fillingForm = true
  try {
    if (others.length) {
      for (const k of others) forgetPage(k)
      fillEverywhere(key, annot.id, v, others)
    } else await task(engine.setFormFieldValue(doc!, page(key), annot as PdfWidgetAnnoObject, v))
  } finally {
    fillingForm = false
  }
  // Its old answer's drawings are for nothing now, wherever the field shows.
  for (const [at, waiting] of awaitingText) if (at === `${key} ${annot.id}` || (before.field && waiting.field === before.field)) awaitingText.delete(at)
  if ('text' in value && /[\u{10000}-\u{10ffff}]/u.test(value.text)) {
    const { field } = annot as PdfWidgetAnnoObject
    const most = field.type === PDF_FORM_FIELD_TYPE.TEXTFIELD ? field.maxLen : 0
    setFieldValue(key, annot.id, most ? [...value.text].slice(0, most).join('') : value.text)
  }
  const { state, places } = fieldState(key, annot.id)
  const { field } = annot as PdfWidgetAnnoObject
  const text = 'text' in value ? value.text : 'options' in field ? field.options.map((o) => o.label).join('') : ''
  // The same answer after all, as a choice picked again or text cut to what fits: PDFium has drawn it
  // over, so it still needs its drawing when that's Writan's.
  if (state === before.state && !NEEDS_FONT.test(text)) return false
  xfaStale = true
  keepDrawing(key, annot.id)
  return places > 1 || others.length || NEEDS_FONT.test(text) ? 'undrawn' : 'drawn'
}

// ── Search and outline

async function search(key: number, query: string, matchCase: boolean): Promise<Match[]> {
  const hits = await task(engine.searchInPage(doc!, page(key), query, matchCase ? 1 : 0))
  return hits.map((h) => ({ start: h.charIndex, count: h.charCount, boxes: h.rects.map(toBox) }))
}

/**
 * Folded text by page key (see searchFold). The viewer's scan check remembers some pages while
 * they're open; Find fills in the rest and only asks PDFium for matches on possible pages.
 * Kept until the page changes, up to SEARCH_TEXT_BYTES.
 */
const searchTexts = new Map<number, string>()
const SEARCH_TEXT_BYTES = 24 * 1024 * 1024
let searchTextBytes = 0

function forgetSearchText(key: number) {
  const text = searchTexts.get(key)
  if (text !== undefined) searchTextBytes -= text.length * 2
  searchTexts.delete(key)
  modelPages.delete(key)
}

/** Matches on a page, in the text it's searched in (see searchText). */
async function searchPage(key: number, query: string, matchCase: boolean): Promise<Match[]> {
  searchText(key)
  return modelPages.has(key) ? searchModel(key, query, matchCase) : search(key, query, matchCase)
}

/** Pages searched in their reading-order text, not PDFium's (see searchText). */
const modelPages = new Set<number>()

const pageModel = (key: number) => {
  const p = page(key)
  return buildPageText(glyphs(key), [], p.size.width, p.size.height)
}

/** A marked page might have /ActualText beyond U+FFFF. Only a search needs to inspect the marks. */
function mayHaveActualTextExtras(pagePtr: number, inspectMarks: boolean): boolean {
  const len = scratch(4)
  try {
    const objects = mod.FPDFPage_CountObjects(pagePtr)
    for (let i = 0; i < objects; i++) {
      const obj = mod.FPDFPage_GetObject(pagePtr, i)
      if (mod.FPDFPageObj_GetType(obj) !== 1) continue
      const marks = mod.FPDFPageObj_CountMarks(obj)
      if (marks && !inspectMarks) return true
      for (let m = 0; m < marks; m++) {
        const mark = mod.FPDFPageObj_GetMark(obj, m)
        if (!mark || !mod.FPDFPageObjMark_GetParamBlobValue(mark, 'ActualText', 0, 0, len)) continue
        const bytes = mod.pdfium.getValue(len, 'i32')
        const buf = scratch(Math.max(1, bytes))
        mod.FPDFPageObjMark_GetParamBlobValue(mark, 'ActualText', buf, bytes, len)
        const text = pdfString(heap().HEAPU8.slice(buf, buf + bytes))
        free(buf)
        if (/[\u{10000}-\u{10ffff}]/u.test(text)) return true
      }
    }
    return false
  } finally {
    free(len)
  }
}

/**
 * Matches in the page's reading-order text (text/model.ts): letters compared ignoring case
 * unless `matchCase`, any run of spaces and line breaks matching any other.
 */
function searchModel(key: number, query: string, matchCase: boolean): Match[] {
  const needle = query.trim().replace(/\s+/g, ' ')
  if (!needle) return []
  const text = pageModel(key)
  // The page's characters in reading order, a space between lines, and each one's position.
  let hay = ''
  const at: number[] = []
  const fold = (c: string) => {
    const lower = matchCase ? c : c.toLowerCase()
    return lower.length === c.length ? lower : c
  }
  text.lines.forEach((line, li) => {
    if (li && !hay.endsWith(' ')) {
      hay += ' '
      at.push(-1)
    }
    for (let p = line.start; p < line.end; p++) {
      const c = fold(String.fromCodePoint(text.codes[p]))
      hay += c
      for (let u = 0; u < c.length; u++) at.push(p)
    }
  })
  const find = [...needle].map(fold).join('')
  const out: Match[] = []
  for (let i = hay.indexOf(find); i !== -1; i = hay.indexOf(find, i + find.length)) {
    const positions = [...new Set(at.slice(i, i + find.length).filter((p) => p !== -1))]
    const ids = positions.map((p) => text.ids[p]).filter((id) => id >= 0)
    if (!ids.length) continue
    out.push({ start: ids[0], count: 0, ids, boxes: idBoxes(text, ids) })
  }
  return out
}

function pdfiumText(tp: number, count: number): string {
  if (count <= 0) return ''
  const buf = scratch(2 * (count + 1))
  try {
    // UTF-16 units written, with the closing zero. Read as units, so nothing is replaced or cut short.
    const units = Math.max(0, Math.min(count, mod.FPDFText_GetText(tp, 0, count, buf) - 1))
    const view = new Uint16Array(heap().HEAPU8.buffer, buf, units)
    const parts: string[] = []
    for (let i = 0; i < units; i += 8192) parts.push(Reflect.apply(String.fromCharCode, null, view.subarray(i, i + 8192)))
    return parts.join('')
  } finally {
    free(buf)
  }
}

function needsModel(text: string, pagePtr: number, inspectMarks: boolean): boolean {
  // PDFium turns English words round in a right-to-left line and leaves out characters beyond U+FFFF.
  for (let i = 0; i < text.length; i++) if (RTL_CODE(text.charCodeAt(i))) return true
  return mayHaveActualTextExtras(pagePtr, inspectMarks)
}

function rememberFolded(key: number, folded: string) {
  searchTexts.set(key, folded)
  searchTextBytes += folded.length * 2
  for (const oldest of searchTexts.keys()) {
    if (searchTextBytes <= SEARCH_TEXT_BYTES) break
    forgetSearchText(oldest)
  }
}

// Scan detection has already opened this text page. Seed the search prefilter while it's open,
// without building reading-order models, walking large drawings or displacing a search's entries.
const PRELOAD_TEXT_BYTES = 1024 * 1024
const PRELOAD_PAGES = 512
function rememberForSearch(key: number, pc: PageCtx, tp: number, count: number) {
  if (searchTexts.size >= PRELOAD_PAGES || searchTexts.has(key)) return
  if (count <= 0 || count > 16_384 || searchTextBytes + count * 2 > PRELOAD_TEXT_BYTES) return
  try {
    if (mod.FPDFPage_CountObjects(pc.pagePtr) > 512) return
    const text = pdfiumText(tp, count)
    if (!needsModel(text, pc.pagePtr, false)) {
      const folded = searchFold(text)
      if (folded) rememberFolded(key, folded)
    }
  } catch {
    // A failed prefilter must not interrupt scan detection. Find can try again on demand.
  }
}

/** The page's text, as FPDFText_FindStart searches it, folded. */
function searchText(key: number): string {
  const known = searchTexts.get(key)
  if (known !== undefined) return known
  const pc = ctx().acquirePage(page(key).index)
  let text: string
  try {
    const tp = pc.getTextPage()
    text = pdfiumText(tp, mod.FPDFText_CountChars(tp))
    if (needsModel(text, pc.pagePtr, true)) {
      text = textOf(pageModel(key))
      modelPages.add(key)
    }
  } finally {
    pc.release()
  }
  const folded = searchFold(text)
  rememberFolded(key, folded)
  return folded
}

/**
 * Matches on the first of `keys`, and on as many after it as fit in BATCH_BUDGET_MS. `searched`
 * is how many of `keys` that was; the caller asks again for the rest.
 */
async function searchBatch(keys: number[], query: string, matchCase: boolean, firstHit = false): Promise<{ hits: { key: number; matches: Match[] }[]; searched: number }> {
  const started = performance.now()
  // PDFium's leading-whitespace search path can match across skipped words, which the
  // contiguous folded-text prefilter cannot rule out safely.
  const skipPrefilter = /^\s/.test(query)
  const folded = skipPrefilter ? '' : searchFold(query)
  const hits: { key: number; matches: Match[] }[] = []
  let searched = 0
  for (const key of keys) {
    if (searched && performance.now() - started > BATCH_BUDGET_MS) break
    if (!skipPrefilter && folded && !searchText(key).includes(folded)) {
      searched++
      continue
    }
    // Return the first hit before another possible match costs a page search. A lone hit
    // can still finish in one trip if the filter rules out the remaining pages.
    if (firstHit && hits.length) break
    searched++
    const matches = await searchPage(key, query, matchCase)
    if (matches.length) hits.push({ key, matches })
  }
  return { hits, searched }
}

/** Forget what's remembered about a page: its content changed. */
function forgetPage(key: number) {
  forgetSearchText(key)
  forgetPhoto(key)
}

/** Forget what's remembered about every page: the pages changed, or another document opened. */
function forgetPages() {
  fits.clear()
  layeredMarks.clear()
  searchTexts.clear()
  modelPages.clear()
  searchTextBytes = 0
  photos.clear()
  photoBytes = 0
}

// ── Attached files

/** An attachment's name, size and description, as AttachedFile has them. */
function fileFacts(att: number): Pick<AttachedFile, 'name' | 'size' | 'description'> {
  const name = wide((buf, len) => mod.FPDFAttachment_GetName(att, buf, len)).trim() || 'Attachment'
  const description = wide((buf, len) => mod.EPDFAttachment_GetDescription(att, buf, len)).trim() || undefined
  const out = scratch(4)
  try {
    const size = mod.EPDFAttachment_GetIntegerValue(att, 'Size', out) ? mod.pdfium.getValue(out, 'i32') : -1
    return { name, description, size: size >= 0 ? size : undefined }
  } finally {
    free(out)
  }
}

/** Calls `fn` with each annotation on a page that holds a file, the file, and its place among them, until it returns true. */
function eachFileMark(pagePtr: number, fn: (annot: number, att: number, nth: number) => boolean | void) {
  let nth = 0
  for (let i = 0, n = mod.FPDFPage_GetAnnotCount(pagePtr); i < n; i++) {
    const annot = mod.FPDFPage_GetAnnot(pagePtr, i)
    if (!annot) continue
    try {
      if (mod.FPDFAnnot_GetSubtype(annot) !== PdfAnnotationSubtype.FILEATTACHMENT || mod.FPDFAnnot_HasKey(annot, REMOVED)) continue
      const att = mod.FPDFAnnot_GetFileAttachment(annot)
      if (att && fn(annot, att, nth++)) return
    } finally {
      mod.FPDFPage_CloseAnnot(annot)
    }
  }
}

/** The files that marks on a page hold. */
function markedFiles(key: number, pagePtr: number): AttachedFile[] {
  const out: AttachedFile[] = []
  eachFileMark(pagePtr, (annot, att, nth) => {
    const facts = fileFacts(att)
    out.push({ key, nth, ...facts, description: annotString(annot, 'Contents').trim() || facts.description })
  })
  return out
}

function attachments(): AttachedFile[] {
  const { docPtr } = ctx()
  const out: AttachedFile[] = []
  for (let i = 0, n = mod.FPDFDoc_GetAttachmentCount(docPtr); i < n; i++) {
    const att = mod.FPDFDoc_GetAttachment(docPtr, i)
    if (att) out.push({ index: i, ...fileFacts(att) })
  }
  return out
}

/** The bytes of an attachment PDFium found. */
function fileBytes(att: number): ArrayBuffer {
  const len = scratch(4)
  try {
    if (!att || !mod.FPDFAttachment_GetFile(att, 0, 0, len)) throw new Error('Writan couldn’t read this file from the PDF.')
    const size = mod.pdfium.getValue(len, 'i32') >>> 0
    const buf = scratch(Math.max(1, size))
    try {
      if (!mod.FPDFAttachment_GetFile(att, buf, size, len)) throw new Error('Writan couldn’t read this file from the PDF.')
      return heap().HEAPU8.slice(buf, buf + size).buffer
    } finally {
      free(buf)
    }
  } finally {
    free(len)
  }
}

function attachment(file: AttachedFile): ArrayBuffer {
  if (file.index !== undefined) return fileBytes(mod.FPDFDoc_GetAttachment(ctx().docPtr, file.index))
  const index = file.key === undefined ? undefined : byKey.get(file.key)
  let bytes: ArrayBuffer | null = null
  if (index !== undefined) {
    const pc = ctx().acquirePage(index)
    try {
      eachFileMark(pc.pagePtr, (_, att, nth) => {
        if (nth !== file.nth) return false
        bytes = fileBytes(att)
        return true
      })
    } finally {
      pc.release()
    }
  }
  if (!bytes) throw new Error('That attached file is no longer in the PDF.')
  return bytes
}

/** An attached file that decompresses to more than this isn't read, so a hostile one can't take the memory. */
const MAX_ATTACHED = 512 * 1024 * 1024

async function readAttachment(file: AttachedFile): Promise<ArrayBuffer> {
  try {
    return attachment(file)
  } catch (err) {
    const pdf = await reader(savedCopy(), '')
    const data = pdf && (await attachedFile(pdf, file, MAX_ATTACHED))
    if (data) return data.slice().buffer
    throw err
  }
}

/** A bookmark with the key of the page it leads to, and how high on it in PDF space. */
interface Bookmark extends Pick<OutlineItem, 'id' | 'title' | 'url'> {
  key?: number
  y?: number
  children: Bookmark[]
}
/** The file's bookmarks, read before a page is deleted: PDFium can't say later where those to it led, also once it's back. */
let bookmarks: Bookmark[] | null = null

async function readBookmarks(): Promise<Bookmark[]> {
  if (bookmarks) return bookmarks
  let id = 0
  const convert = (b: PdfBookmarkObject): Bookmark => {
    const dest = destination(b.target)
    const to = dest && doc!.pages[dest.index]
    return { id: id++, title: b.title, key: to ? info(to).key : undefined, y: dest?.y, url: linkTarget(b.target)?.url, children: (b.children ?? []).map(convert) }
  }
  return (bookmarks = (await task(engine.getBookmarks(doc!))).bookmarks.map(convert))
}

/** The bookmarks as a save would leave them: one to a deleted page goes, and its own take its place. */
async function outline(): Promise<OutlineItem[]> {
  const convert = ({ key, y, children, ...rest }: Bookmark): OutlineItem[] => {
    const under = children.flatMap(convert)
    if (key === undefined) return [{ ...rest, children: under }]
    const page = byKey.get(cameBackAs(key))
    return page === undefined ? under : [{ ...rest, page, y: topFromPdfY(page, y), children: under }]
  }
  return (await readBookmarks()).flatMap(convert)
}

// ── Page edits happen in place: no re-parsing or re-saving the file.

function rotate(keys: number[], quarterTurns: number) {
  const c = ctx()
  for (const key of keys) {
    const pc = c.acquirePage(indexOf(key))
    try {
      mod.FPDFPage_SetRotation(pc.pagePtr, (((mod.FPDFPage_GetRotation(pc.pagePtr) + quarterTurns) % 4) + 4) % 4)
    } finally {
      pc.release()
    }
  }
  return readPages()
}

function withIndices<T>(indices: number[], fn: (ptr: number) => T): T {
  const ptr = scratch(Math.max(4, indices.length * 4))
  indices.forEach((v, i) => mod.pdfium.setValue(ptr + i * 4, v, 'i32'))
  try {
    return fn(ptr)
  } finally {
    free(ptr)
  }
}

function move(key: number, to: number) {
  if (!withIndices([indexOf(key)], (ptr) => mod.FPDF_MovePages(ctx().docPtr, ptr, 1, to))) throw new Error('Couldn’t move the page')
  return readPages()
}

/**
 * Copy a page after itself. Its form fields are fields of their own, with names the form doesn't use
 * yet: `names`, or ones chosen here, which come back for the journal, so that a replay gives the same.
 */
async function duplicate(key: number, names?: Record<string, string>): Promise<{ pages: PageInfo[]; names: Record<string, string> }> {
  const index = indexOf(key)
  const layers = await pageLayers([index], hasParents(index))
  const copy = copyPage(index, names)
  await matchLayers([index + 1], layers)
  return copy
}

/** Whether a field on a page has one above it. */
function hasParents(index: number): boolean {
  let parents = false
  eachAnnot(index, (annot) => {
    if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET && mod.FPDFAnnot_HasKey(annot, 'Parent')) parents = true
  })
  return parents
}

function copyPage(index: number, names?: Record<string, string>): { pages: PageInfo[]; names: Record<string, string> } {
  const docPtr = ctx().docPtr
  picturesAdded = true
  let fields = false
  eachAnnot(index, (annot) => {
    if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET) fields = true
  })
  const parents = hasParents(index)
  if (parents) numberMarks(index)
  settleDrawings()
  if (parents) {
    // PDFium can't copy a field above its boxes, so the page comes in as an inserted one does.
    let bytes = ownNames(() => plainCopy(docPtr))
    if (marksRemoved) dropRemoved(bytes)
    if (fieldsRestored) bytes = adoptFields(bytes)
    const fixed = prepareImport(bytes, new Set([mod.EPDFDoc_GetPageObjectNumberByIndex(docPtr, index)]), () => bytes, names)
    if (!fixed) throw new Error('Couldn’t duplicate the page')
    if (fixed.joined) joinOnSave = true
    // Little more than the page (see prepareImport), not the whole document a second time.
    const src = openSource(fixed.bytes, '')
    try {
      if (!withIndices([index], (ptr) => mod.FPDF_ImportPagesByIndex(docPtr, src.docPtr, ptr, 1, index + 1))) throw new Error('Couldn’t duplicate the page')
      restoreParents(docPtr, index + 1, 1)
    } finally {
      src.close()
    }
    return { pages: readPages(), names: fixed.names }
  }
  if (!ownNames(() => withIndices([index], (ptr) => mod.FPDF_ImportPagesByIndex(docPtr, docPtr, ptr, 1, index + 1)))) throw new Error('Couldn’t duplicate the page')
  ownPopups(index + 1, popupMarks(index))
  const pages = readPages()
  return { pages, names: fields ? renameFields(index + 1, names) : {} }
}

/**
 * Give the fields on a page PDFium copied names of their own, and mark them to join the form when
 * it's saved. Each is one object with its box, so that's all that ties it to the field it's a copy of.
 */
function renameFields(index: number, names: Record<string, string> = {}): Record<string, string> {
  const { docPtr } = ctx()
  /** Calls `fn` with each field on a page, while a form that knows the page is open. */
  const eachField = (i: number, shown: boolean, fn: (annot: number, form: number) => void) => {
    // Through acquirePage, which notes what has no drawing before the form makes PDFium draw it.
    const pc = shown ? ctx().acquirePage(i) : null
    const pagePtr = pc?.pagePtr ?? 0
    const info = mod.PDFiumExt_OpenFormFillInfo()
    const form = mod.PDFiumExt_InitFormFillEnvironment(docPtr, info)
    if (pagePtr) mod.FORM_OnAfterLoadPage(pagePtr, form)
    try {
      for (let k = shown ? i : mod.FPDF_GetPageCount(docPtr) - 1; k >= (shown ? i : 0); k--) {
        if (!shown && k === i) continue
        eachAnnot(k, (annot) => {
          if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET) fn(annot, form)
        })
      }
    } finally {
      if (pagePtr) mod.FORM_OnBeforeClosePage(pagePtr, form)
      mod.PDFiumExt_ExitFormFillEnvironment(form)
      mod.PDFiumExt_CloseFormFillInfo(info)
      pc?.release()
    }
  }
  const used = new Set<string>()
  // Every other page's.
  eachField(index, false, (annot, form) => used.add(wide((buf, len) => mod.FPDFAnnot_GetFormFieldName(form, annot, buf, len)) || annotString(annot, 'T')))
  // A name with a dot in it is the full name of a field under another.
  const taken = (name: string) => used.has(name) || [...used].some((n) => n.startsWith(`${name}.`) || name.startsWith(`${n}.`))
  /** The new names, by the old ones. */
  const given = new Map<string, string>()
  const olds = new Map<number, string>()
  const rename = () =>
    eachAnnot(index, (annot, _, place) => {
      if (mod.FPDFAnnot_GetSubtype(annot) !== PdfAnnotationSubtype.WIDGET || !mod.FPDFAnnot_HasKey(annot, 'T')) return
      const name = olds.get(place) ?? annotString(annot, 'T')
      olds.set(place, name)
      let to = given.get(name) ?? (Object.hasOwn(names, name) ? names[name] : undefined)
      for (let k = 2; to === undefined; k++) if (!taken(`${name}_${k}`)) to = `${name}_${k}`
      given.set(name, to)
      used.add(to)
      setAnnotString(annot, 'T', to)
      // One from inserted pages is marked already, with its own form's fonts.
      if (!mod.FPDFAnnot_HasKey(annot, JOIN)) setAnnotString(annot, JOIN, 'true')
    })
  rename()
  // The form can have a field of that name that's on no page. Then PDFium takes the copy for that one.
  for (let tries = 0; given.size && tries < 100; tries++) {
    const own = new Set<number>()
    const as: [name: string, field: number][] = []
    eachField(index, true, (annot, form) => {
      own.add(mod.EPDFAnnot_GetObjectNumber(annot))
      as.push([annotString(annot, 'T'), mod.EPDFAnnot_GetFormFieldObjectNumber(form, annot)])
    })
    const strangers = new Set(as.filter(([, field]) => !own.has(field)).map(([name]) => name))
    let again = false
    for (const [old, name] of given) {
      if (!strangers.has(name) || Object.hasOwn(names, old)) continue
      given.delete(old)
      again = true
    }
    if (!again) break
    rename()
  }
  if (given.size) joinOnSave = true
  return Object.fromEntries(given)
}

/** Which mark each popup on a page belongs to, both by their place on it. */
function popupMarks(index: number): [popup: number, mark: number][] {
  const places = new Map<number, number>()
  const popups: [popup: number, num: number][] = []
  eachAnnot(index, (annot, num, place) => {
    if (num) places.set(num, place)
    if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.POPUP) popups.push([place, linkedNum(annot, 'Parent')])
  })
  return popups.flatMap(([popup, num]) => (places.has(num) ? [[popup, places.get(num)!] as [number, number]] : []))
}

/** PDFium's copy of a popup still belongs to the mark it was copied with: give it to that mark's copy, which has the same place. */
function ownPopups(index: number, marks: [popup: number, mark: number][]) {
  const { docPtr } = ctx()
  for (const [at, of] of marks) {
    const popup = mod.EPDFPage_GetAnnotRaw(docPtr, index, at)
    const mark = mod.EPDFPage_GetAnnotRaw(docPtr, index, of)
    if (popup && mark) mod.EPDFAnnot_SetLinkedAnnot(popup, 'Parent', mark)
    if (popup) mod.FPDFPage_CloseAnnot(popup)
    if (mark) mod.FPDFPage_CloseAnnot(mark)
  }
}

function insertBlank(at: number, width: number, height: number) {
  const ptr = mod.FPDFPage_New(ctx().docPtr, at, width, height)
  if (!ptr) throw new Error('Couldn’t add a page')
  mod.FPDF_ClosePage(ptr)
  return readPages()
}

/** A document's bytes as PDFium would save them. */
function saveDocument(docPtr: number): Uint8Array {
  const writer = mod.PDFiumExt_OpenFileWriter()
  try {
    if (!mod.PDFiumExt_SaveAsCopy(docPtr, writer)) throw new Error('Couldn’t copy the pages')
    const size = mod.PDFiumExt_GetFileWriterSize(writer)
    const ptr = scratch(size)
    try {
      mod.PDFiumExt_GetFileWriterData(writer, ptr, size)
      return heap().HEAPU8.slice(ptr, ptr + size)
    } finally {
      free(ptr)
    }
  } finally {
    mod.PDFiumExt_CloseFileWriter(writer)
  }
}

/** Open `bytes` as a second document, only to copy pages out of it. */
function openSource(bytes: Uint8Array, password: string) {
  const ptr = scratch(bytes.length)
  heap().HEAPU8.set(bytes, ptr)
  const docPtr = mod.FPDF_LoadMemDocument(ptr, bytes.length, password)
  if (!docPtr) {
    const locked = mod.FPDF_GetLastError() === 4
    free(ptr)
    throw new Error(locked ? 'That PDF is password protected, so its pages can’t be inserted.' : 'That file isn’t a PDF Writan can read.')
  }
  return {
    docPtr,
    close() {
      mod.FPDF_CloseDocument(docPtr)
      free(ptr)
    },
  }
}

/**
 * After an import of relinked pages (relink.ts), point each copied field and popup at its copied
 * parent again, then take away the /Type that let a parent field pass for an annotation.
 */
function restoreParents(docPtr: number, from: number, count: number) {
  for (const pass of ['relink', 'untype'] as const) {
    for (let index = from; index < from + count; index++) {
      if (mod.EPDFPage_GetAnnotCountRaw(docPtr, index) === 0) continue
      const pagePtr = mod.FPDF_LoadPage(docPtr, index)
      if (!pagePtr) continue
      try {
        for (let i = mod.FPDFPage_GetAnnotCount(pagePtr) - 1; i >= 0; i--) {
          let annot = mod.FPDFPage_GetAnnot(pagePtr, i)
          // Up the chain of parents; shared ones are done once, then the chain stops at them.
          for (let depth = 0; annot && depth < 32; depth++) {
            let next = 0
            if (pass === 'relink') {
              if (mod.FPDFAnnot_HasKey(annot, ALIAS)) {
                next = mod.FPDFAnnot_GetLinkedAnnot(annot, ALIAS)
                // A widget without a name of its own is one of its parent field's (see insertedParents).
                if (next && depth === 0 && docPtr === ctx().docPtr && !mod.FPDFAnnot_HasKey(annot, 'T')) {
                  const field = mod.EPDFAnnot_GetObjectNumber(next)
                  insertedParents.set(mod.EPDFAnnot_GetObjectNumber(annot), field)
                  const pages = insertedFieldPages.get(field) ?? new Set<number>()
                  insertedFieldPages.set(field, pages.add(mod.EPDFDoc_GetPageObjectNumberByIndex(docPtr, index)))
                }
                if (next) mod.EPDFAnnot_SetLinkedAnnot(annot, 'Parent', next)
                mod.EPDFAnnot_SetLinkedAnnot(annot, ALIAS, 0)
              }
            } else {
              next = mod.FPDFAnnot_GetLinkedAnnot(annot, 'Parent')
              if (depth > 0 && mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.UNKNOWN) mod.EPDFAnnot_SetLinkedAnnot(annot, 'Type', 0)
            }
            mod.FPDFPage_CloseAnnot(annot)
            annot = next
          }
          if (annot) mod.FPDFPage_CloseAnnot(annot)
        }
      } finally {
        mod.FPDF_ClosePage(pagePtr)
      }
    }
  }
}

/** The open document as PDFium saves it, without its encryption, so its strings can be read. */
function plainCopy(docPtr: number): Uint8Array {
  const bytes = saveDocument(docPtr)
  return mod.EPDF_IsEncrypted(docPtr) ? decrypted(bytes) : bytes
}

/** A saved copy of the open document without its encryption. Its objects keep their numbers. */
function decrypted(bytes: Uint8Array, password = openPassword): Uint8Array {
  const copy = openSource(bytes, password)
  try {
    mod.EPDF_RemoveEncryption(copy.docPtr)
    return saveDocument(copy.docPtr)
  } finally {
    copy.close()
  }
}

/** Whether pages inserted into the open document brought form fields: each save adds the ones still on its pages to its form (joinFields). */
let joinOnSave = false
/** Whether undo brought back a page with form fields: they're new objects, which nothing in the form refers to (adoptFields). */
let fieldsRestored = false
/** Whether a field's answer changed. If the form also has its answers as XFA, those are out of date, so each save leaves them out (dropXfa). */
let xfaStale = false
/** Whether pictures or pages were added to the open document, so a picture may be in it twice. */
let picturesAdded = false
/** Whether the file had its small objects in object streams when it opened: each save puts them back (packObjects). */
let packOnSave = false
/** The pages' object numbers in order when the document opened, and those deleted since: each save takes out what still refers to them (pagesRemoved). */
let openedPages: number[] = []
/** The annotations' object numbers on each page deleted since, by the page's, also when undo brought it back. */
const removedPages = new Map<number, number[]>()
/** Deleted pages that undo brought back, each as the copy it put in its place. */
const restoredPages = new Map<number, number>()

/**
 * Copy pages (all, or `indices`) of the PDF in `bytes` into `destPtr` at `at`; returns how many.
 * `saved`: the bytes are PDFium's own output already. `join`: the fields join the form of
 * `destPtr`, which is the open document, under names it doesn't use yet.
 */
function importPages(destPtr: number, bytes: Uint8Array, password: string, at: number, { indices, saved = false, join = false }: { indices?: number[]; saved?: boolean; join?: boolean } = {}): number {
  if (join) picturesAdded = true
  let src = openSource(bytes, password)
  try {
    const all = mod.FPDF_GetPageCount(src.docPtr)
    const picked = indices ?? Array.from({ length: all }, (_, i) => i)
    // Only annotations (form fields, popups) have a /Parent the import would break.
    let relinked = false
    if (picked.some((i) => mod.EPDFPage_GetAnnotCountRaw(src.docPtr, i) > 0)) {
      // Some of the pages: their numbers in `bytes`, so parent fields keep only kids on them.
      const docPtr = src.docPtr
      const pages = saved ? new Set(picked.map((i) => mod.EPDFDoc_GetPageObjectNumberByIndex(docPtr, i))) : undefined
      // Renamed fields get new strings, which an encrypted copy would need to encrypt.
      if (join && mod.EPDF_IsEncrypted(docPtr)) mod.EPDF_RemoveEncryption(docPtr)
      // restoreParents tells the fields on a page apart by number.
      if (!saved) for (const i of picked) numberMarks(i, docPtr, true)
      const fixed = prepareImport(saved ? bytes : saveDocument(docPtr), pages, join ? () => plainCopy(destPtr) : undefined)
      if (fixed) {
        const relinkedSrc = openSource(fixed.bytes, password)
        src.close()
        src = relinkedSrc
        relinked = true
        if (fixed.joined) joinOnSave = true
      }
    }
    if (!withIndices(picked, (ptr) => mod.FPDF_ImportPagesByIndex(destPtr, src.docPtr, ptr, picked.length, at))) throw new Error('Couldn’t insert the pages')
    if (relinked) restoreParents(destPtr, at, picked.length)
    return picked.length
  } finally {
    src.close()
  }
}

async function insertPdf(at: number, bytes: ArrayBuffer, password = '') {
  const source = await sourceLayers(bytes, password)
  const count = importPages(ctx().docPtr, new Uint8Array(bytes), password, at, { join: true })
  const pages = readPages()
  await joinLayers(at, source)
  return { pages, count }
}

/** The layers on each page of a PDF that's about to be inserted, and the ones it lists. Null when it has none. */
async function sourceLayers(bytes: ArrayBuffer, password: string): Promise<{ pages: number[][]; list: Map<number, NewLayer> } | null> {
  const pdf = await openReader(new Uint8Array(bytes), inflate, password, COPY_KEYS).catch(() => null)
  const list = pdf ? await readLayers(pdf, Infinity) : []
  if (!pdf || !list.length) return null
  const src = openSource(new Uint8Array(bytes), password)
  let nums: number[]
  try {
    nums = Array.from({ length: mod.FPDF_GetPageCount(src.docPtr) }, (_, i) => mod.EPDFDoc_GetPageObjectNumberByIndex(src.docPtr, i))
  } finally {
    src.close()
  }
  const pages: number[][] = []
  for (const num of nums) {
    pdf.another()
    pages.push((await layersOn(pdf, num)).layers)
  }
  return { pages, list: newLayers(list) }
}

/** Has the layers of the pages inserted at `at` join the document's. */
async function joinLayers(at: number, source: Awaited<ReturnType<typeof sourceLayers>>) {
  if (!source?.pages.some((ids) => ids.length)) return
  const pdf = await liveObjects()
  if (!pdf) return
  const known = new Map<number, number>()
  const from = Math.max(-1, ...[...copies.added.values()].map((l) => l.place)) + 1
  for (const [i, ids] of source.pages.entries()) {
    const key = info(doc!.pages[at + i]).key
    pdf.another()
    const copy = await layersOn(pdf, key)
    if (ids.length && copies.join(copy, ids, known, source.list, from)) copiedLayers.set(key, new Set(ids.map((id) => known.get(id)!)))
  }
}

/**
 * Insert several PDFs at `at`, in order, as one change: each is opened first, so one that can't
 * be read stops the lot before anything changes, and if a copy still fails, the pages already in
 * come out again.
 */
async function insertPdfs(at: number, files: { name: string; bytes: ArrayBuffer }[]) {
  const docPtr = ctx().docPtr
  for (const f of files) {
    try {
      openSource(new Uint8Array(f.bytes), '').close()
    } catch (err) {
      throw new Error(`${f.name}: ${(err as Error).message}`)
    }
  }
  const before = mod.FPDF_GetPageCount(docPtr)
  const added = () => mod.FPDF_GetPageCount(docPtr) - before
  const sources: { at: number; layers: Awaited<ReturnType<typeof sourceLayers>> }[] = []
  try {
    for (const f of files) {
      sources.push({ at: at + added(), layers: await sourceLayers(f.bytes, '') })
      importPages(docPtr, new Uint8Array(f.bytes), '', at + added(), { join: true })
    }
  } catch (err) {
    // By the page count, so pages a failing copy did add come out too.
    for (let i = added() - 1; i >= 0; i--) mod.FPDFPage_Delete(docPtr, at + i)
    readPages()
    throw err
  }
  const pages = readPages()
  for (const { at, layers } of sources) await joinLayers(at, layers)
  return { pages, count: added() }
}

async function deletePages(keys: number[]) {
  const c = ctx()
  const sorted = [...new Set(keys.map(indexOf))].sort((a, b) => a - b)
  if (sorted.length >= mod.FPDF_GetPageCount(c.docPtr)) throw new Error('A PDF needs at least one page.')
  const layers = await pageLayers(sorted)
  await readBookmarks().catch((err) => console.warn('Couldn’t read the bookmarks', err))
  settleDrawings()
  // Keep a copy for undo.
  trashDoc ||= mod.FPDF_CreateNewDocument()
  const base = mod.FPDF_GetPageCount(trashDoc)
  // With the names given to its marks, which edits before this know them by (nameMarks).
  withIndices(sorted, (ptr) => mod.FPDF_ImportPagesByIndex(trashDoc, c.docPtr, ptr, sorted.length, base))
  const nums = sorted.map((i) => mod.EPDFDoc_GetPageObjectNumberByIndex(c.docPtr, i))
  const was: number[][] = []
  const popups = sorted.map(popupMarks)
  sorted.forEach((i, k) => {
    // PDFium doesn't write a deleted page's list of annotations, so it's noted now.
    const annots: number[] = []
    const places: number[] = []
    eachAnnot(i, (annot, num, place) => {
      annots.push(num)
      places[place] = num
      // Its fields stay in the open document's form. Under another name, they don't get the answers
      // to one that has theirs later: the same field when undo brings the page back, or a copy's.
      if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET && mod.FPDFAnnot_HasKey(annot, 'T')) setAnnotString(annot, 'T', `WritanGone ${crypto.randomUUID()}`)
    })
    if (nums[k] > 0) removedPages.set(nums[k], annots)
    was.push(places)
  })
  for (const i of [...sorted].reverse()) mod.FPDFPage_Delete(c.docPtr, i)
  const token = nextToken++
  deletedPages.set(token, { at: sorted, trashIndices: sorted.map((_, i) => base + i), nums, annots: was, popups, layers })
  return { pages: readPages(), token }
}

async function restorePages(token: number) {
  const saved = deletedPages.get(token)
  if (!saved) throw new Error('Nothing to restore')
  deletedPages.delete(token)
  const docPtr = ctx().docPtr
  picturesAdded = true
  // Ascending order, so each page lands where it was.
  saved.at.forEach((at, i) => {
    withIndices([saved.trashIndices[i]], (ptr) => mod.FPDF_ImportPagesByIndex(docPtr, trashDoc, ptr, 1, at))
    // A copy comes back: to a save, it's the page that was deleted (pagesRemoved).
    const was = saved.nums[i]
    const now = mod.EPDFDoc_GetPageObjectNumberByIndex(docPtr, at)
    if (was > 0 && removedPages.has(was)) restoredPages.set(was, now)
    if (namedPages.has(was)) namedPages.add(now)
    if (givenPages.has(was)) givenPages.add(now)
    ownPopups(at, saved.popups[i])
    eachAnnot(at, (annot, num, place) => {
      if (mod.FPDFAnnot_GetSubtype(annot) !== PdfAnnotationSubtype.WIDGET) return
      fieldsRestored = true
      // One that's its own top field joins the form again, unless it was still to join it.
      if (mod.FPDFAnnot_HasKey(annot, 'T') && !mod.FPDFAnnot_HasKey(annot, 'Parent') && !mod.FPDFAnnot_HasKey(annot, JOIN)) setAnnotString(annot, JOIN, 'true')
      joinOnSave = true
      const parent = insertedParents.get(saved.annots[i][place])
      if (parent === undefined) return
      insertedParents.set(num, parent)
      insertedFieldPages.get(parent)?.add(now)
    })
  })
  const pages = readPages()
  for (const at of saved.at) shareFields(at)
  await matchLayers(saved.at, saved.layers)
  return pages
}

/**
 * The form only knows the boxes that were on a page before it was deleted. A field that also shows on
 * other pages is filled in as an inserted one is, in a form that's shown them all (insertedParents).
 */
function shareFields(index: number) {
  let shared = false
  eachAnnot(index, (annot) => {
    if (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET && !mod.FPDFAnnot_HasKey(annot, 'T')) shared = true
  })
  if (!shared) return
  const pc = ctx().acquirePage(index)
  const form = openForm(pc.pagePtr)
  const field = (annot: number) => (mod.FPDFAnnot_GetSubtype(annot) === PdfAnnotationSubtype.WIDGET && !mod.FPDFAnnot_HasKey(annot, 'T') ? mod.EPDFAnnot_GetFormFieldObjectNumber(form.handle, annot) : 0)
  try {
    const here = new Set<number>()
    eachAnnot(index, (annot) => here.add(field(annot)))
    here.delete(0)
    for (const p of doc!.pages) {
      eachAnnot(p.index, (annot, num) => {
        const parent = field(annot)
        if (!here.has(parent)) return
        insertedParents.set(num, parent)
        const pages = insertedFieldPages.get(parent) ?? new Set<number>()
        insertedFieldPages.set(parent, pages.add(info(p).key))
      })
    }
  } finally {
    form.close()
    pc.release()
  }
}

async function extract(keys: number[]) {
  const indices = keys.map(indexOf)
  const docPtr = ctx().docPtr
  indices.forEach((i) => numberMarks(i))
  settleDrawings()
  const nums = indices.map((i) => mod.EPDFDoc_GetPageObjectNumberByIndex(docPtr, i))
  const layered = copies.any || (await isLayered())
  if (!layered && !indices.some((i) => mod.EPDFPage_GetAnnotCountRaw(docPtr, i) > 0)) return trimmed(new Uint8Array(await task(engine.extractPages(doc!, indices))))
  // Pages with form fields or popups go through importPages, so their links come along.
  const out = mod.FPDF_CreateNewDocument()
  try {
    const written = writtenDocument()
    importPages(out, written, openPassword, 0, { indices, saved: true })
    const bytes = saveDocument(out)
    return trimmed(layered ? await withLayers(bytes, nums.map((_, i) => mod.EPDFDoc_GetPageObjectNumberByIndex(out, i)), written, nums) : bytes)
  } finally {
    mod.FPDF_CloseDocument(out)
  }
}

/** Gives pages taken out into a file of their own, `bytes`, the layers they had in `written`: PDFium leaves the list of them behind. */
async function withLayers(bytes: Uint8Array, pages: number[], written: Uint8Array, from: number[]): Promise<Uint8Array> {
  const source = await openReader(written, inflate, openPassword, COPY_KEYS)
  const file = source && (await openReader(bytes, inflate, '', COPY_KEYS))
  if (!file) return bytes
  const list = newLayers(await readLayers(source, Infinity))
  const known = new Map<number, number>()
  const own = new LayerCopies()
  for (const [i, page] of pages.entries()) {
    source.another()
    file.another()
    own.join(await layersOn(file, page), (await layersOn(source, from[i])).layers, known, list)
  }
  return own.place(bytes)
}

// ── Open and save

/** PDFium's errors for a wrong password (FPDF_ERR_PASSWORD) and an unsupported security handler (FPDF_ERR_SECURITY). */
const PASSWORD_ERROR = 4
const SECURITY_ERROR = 5
/** A damaged file with nothing in it that can be shown. */
const INCOMPLETE = 1001
/** The permission to add and change annotations (ISO 32000-2, table 22, bit 6). Whoever has the owner password has them all. */
const MAY_COMMENT = 1 << 5

function openIn(content: ArrayBuffer, password: string): Promise<PdfDocumentObject> {
  fileLength = content.byteLength
  return task(engine.openDocumentBuffer({ id: DOC_ID, content }, { password }))
}

/** Opens a file in PDFium with the fonts its text needs, or as it is when it's whole but PDFium can't read it with a font added. */
async function openWithFonts(bytes: ArrayBuffer, password: string): Promise<PdfDocumentObject> {
  const content = await getPageFonts(bytes, password)
  try {
    return await openIn(content, password)
  } catch (err) {
    if (content === bytes || !lastSection(new Uint8Array(bytes))) throw err
    console.warn('Opening this PDF with a font added failed', err)
    fontUndo = []
    return openIn(bytes, password)
  }
}

async function open(bytes: ArrayBuffer, password: string, shown?: Layers): Promise<OpenResult> {
  // A preview opens each new version in the same worker; the old one goes first.
  closeView()
  if (doc) {
    const old = doc
    doc = null
    await task(engine.closeDocument(old)).catch(() => {})
  }
  forgetPhotos()
  forgetPages()
  forgetSecurity()
  seeThroughs.clear()
  switchedBack = false
  onlyShown = false
  edits = 0
  awaitingText.clear()
  notPhotos.clear()
  plainStreams.clear()
  fileJpegs = null
  packOnSave = usesObjectStreams(new Uint8Array(bytes))
  let recovered: OpenResult['recovered']
  let opened: PdfDocumentObject
  try {
    opened = await openWithFonts(bytes, password)
  } catch (err) {
    // A file cut off before its end, or that lost its table: open what's whole in it (recover.ts).
    // PDFium can also "repair" a damaged file itself and then fail on a page, so any error but a
    // wrong password is worth a try; if nothing comes of it, the error stays the first one.
    if ((err as { code?: number }).code === PASSWORD_ERROR || (err as { code?: number }).code === SECURITY_ERROR) throw err
    const fixed = await recoverFile(new Uint8Array(bytes), password).catch(() => null)
    const withFont = fontUndo.length > 0
    fontUndo = []
    if (fixed === 'not-mine') throw err
    if (fixed === 'password') throw Object.assign(new Error('This PDF is password protected.'), { code: PASSWORD_ERROR })
    if (fixed === 'no-pages') throw Object.assign(new Error('This PDF is cut off before its first whole page, so there’s nothing in it to show.'), { code: INCOMPLETE })
    if (fixed === 'locked') throw Object.assign(new Error('This PDF is password protected and cut off before its end, without the part that unlocks it.'), { code: INCOMPLETE })
    if (fixed) recovered = { pages: fixed.pages, lost: fixed.lost, cut: fixed.cut }
    // Without anything to repair, what PDFium couldn't read may be the font added to it.
    else if (!withFont) throw err
    opened = await (fixed ? openWithFonts(fixed.bytes.buffer, password) : openIn(bytes, password)).catch(() => {
      throw err
    })
  }
  doc = opened
  openPassword = password
  const file = fileBytesNow()
  layered = file && find(file, '/OCProperties') !== -1 ? 'yes' : file && find(file, '/ObjStm') !== -1 ? 'maybe' : 'no'
  if (shown && (await isLayered())) {
    // What's hidden is marked in a copy, which is opened instead.
    const copy = savedCopy()
    const pdf = await reader(copy, '')
    const marked = pdf && (await hideLayers(copy, pdf, shown))
    if (marked) {
      doc = null
      await task(engine.closeDocument(opened))
      fileLength = marked.byteLength
      doc = opened = await task(engine.openDocumentBuffer({ id: DOC_ID, content: marked.slice().buffer }, { password: '' }))
      openPassword = ''
      onlyShown = true
    }
  }
  setPages(opened.pages)
  watchPages()
  hasForms = mod.FPDF_GetFormType(ctx().docPtr) !== 0
  joinOnSave = false
  fieldsRestored = false
  xfaStale = false
  marksRemoved = false
  bookmarks = null
  copies = new LayerCopies()
  copiedLayers.clear()
  givenNames.clear()
  namedPages.clear()
  givenPages.clear()
  picturesAdded = false
  openedPages = opened.pages.map((p) => p.objectNumber)
  removedPages.clear()
  restoredPages.clear()
  const pages = opened.pages.map(info)
  const meta: DocMeta = {}
  try {
    const m = await task(engine.getMetadata(doc))
    meta.title = m.title || undefined
    meta.author = m.author || undefined
    meta.producer = m.creator || m.producer || undefined
  } catch {
    /* metadata is optional */
  }
  const version = scratch(4)
  if (mod.FPDF_GetFileVersion(ctx().docPtr, version)) {
    const v = mod.pdfium.getValue(version, 'i32')
    meta.version = `${Math.floor(v / 10)}.${v % 10}`
  }
  free(version)
  return { pages, meta, encrypted: opened.isEncrypted, hasForm: hasForms, signed: isSigned(), attachments: Math.max(0, mod.FPDFDoc_GetAttachmentCount(ctx().docPtr)), comments: !!(mod.FPDF_GetDocPermissions(ctx().docPtr) & MAY_COMMENT), layered, recovered }
}

/**
 * Whether a certificate signature's byte range still fits around its contents in the open file.
 * Empty signature fields don't count, and neither do signatures an earlier save already broke.
 */
function isSigned(): boolean {
  const { docPtr, filePtr } = ctx() as DocCtx & { filePtr?: number }
  if (!filePtr) return false
  const range = scratch(16)
  try {
    for (let i = mod.FPDF_GetSignatureCount(docPtr) - 1; i >= 0; i--) {
      if (mod.FPDFSignatureObj_GetByteRange(mod.FPDF_GetSignatureObject(docPtr, i), range, 4) !== 4) continue
      const [from, before, after, length] = [0, 4, 8, 12].map((o) => mod.pdfium.getValue(range + o, 'i32'))
      const at = (n: number) => heap().HEAPU8[filePtr + n]
      if (from === 0 && before > 0 && after > before && length >= 0 && after + length <= fileLength && at(before) === 0x3c && at(after - 1) === 0x3e) return true
    }
    return false
  } finally {
    free(range)
  }
}

async function save(): Promise<ArrayBuffer> {
  settleDrawings()
  let bytes = writtenDocument()
  if (fontUndo.length) bytes = withoutFonts(bytes, fontUndo)
  const pages = doc!.pages
  const moved = removedPages.size || pages.length !== openedPages.length || pages.some((p, i) => p.objectNumber !== openedPages[i])
  // One reading of the file serves both steps that need one here, while the bytes stay in place.
  let parsed: ReturnType<typeof parse> | undefined
  if (xfaStale && moved) {
    try {
      parsed = parse(bytes)
    } catch {
      // Each step reads it itself, and gives up.
    }
  }
  if (xfaStale) dropXfa(bytes, parsed)
  if (joinOnSave) {
    const joined = joinFields(bytes)
    if (joined !== bytes) parsed = undefined
    bytes = joined
  }
  if (moved) bytes = await pagesRemoved(bytes, { removed: removedPages, restored: restoredPages, opened: openedPages, current: pages.map((p) => p.objectNumber) }, openPassword, parsed)
  return trimmed(bytes)
}

/** The bytes of a file PDFium saved, ready to hand out: without what nothing in it uses, and with readable metadata. They're changed in place. */
async function trimmed(bytes: Uint8Array): Promise<ArrayBuffer> {
  // Comparing an encrypted file's pictures takes a decrypted copy, so only when there may be repeats.
  const length = compact(bytes, picturesAdded ? decrypted : undefined)
  const buffer = bytes.buffer as ArrayBuffer & { transfer?: (length: number) => ArrayBuffer }
  // Shrinks the buffer without a second copy, where the browser can.
  const read: { parsed?: Parameters<typeof packObjects>[2] } = {}
  const repaired = await repairMetadata(length === buffer.byteLength ? buffer : (buffer.transfer?.(length) ?? buffer.slice(0, length)), openPassword, read)
  return packOnSave ? packObjects(repaired, openPassword, read.parsed) : repaired
}

/** Whether a field's widget has a value, its own or one of the fields above it. */
function hasAnswer(widget: number): boolean {
  let annot = widget
  try {
    for (let depth = 0; annot && depth < 32; depth++) {
      if (mod.FPDFAnnot_HasKey(annot, 'V')) return mod.FPDFAnnot_GetValueType(annot, 'V') !== 3 /* a string */ || !!annotString(annot, 'V')
      const parent = mod.FPDFAnnot_GetLinkedAnnot(annot, 'Parent')
      if (annot !== widget) mod.FPDFPage_CloseAnnot(annot)
      annot = parent
    }
    return false
  } finally {
    if (annot && annot !== widget) mod.FPDFPage_CloseAnnot(annot)
  }
}

/**
 * Flattening keeps what prints, so in the copy, marks shown on screen are made to print too
 * (files from other apps and earlier versions often lack the flag), and marks that will be baked
 * in but have no drawing of their own get one, as the editor draws them.
 */
function printShownMarks(pagePtr: number) {
  const count = mod.FPDFPage_GetAnnotCount(pagePtr)
  for (let i = 0; i < count; i++) {
    const annot = mod.FPDFPage_GetAnnot(pagePtr, i)
    if (!annot) continue
    try {
      const subtype = mod.FPDFAnnot_GetSubtype(annot)
      // Form fields are flattened as they print, and an answer with no drawing gets one. Links and popups have nothing to draw.
      if (subtype === PdfAnnotationSubtype.WIDGET && !(mod.EPDFAnnot_GetAvailableAppearanceModes(annot) & HAS_NORMAL) && hasAnswer(annot)) mod.EPDFAnnot_GenerateFormFieldAP(annot)
      if (subtype === PdfAnnotationSubtype.WIDGET || subtype === PdfAnnotationSubtype.LINK || subtype === PdfAnnotationSubtype.POPUP) continue
      let flags = mod.FPDFAnnot_GetFlags(annot)
      if (flags & PdfAnnotationFlags.HIDDEN) continue
      if (!(flags & (PdfAnnotationFlags.PRINT | PdfAnnotationFlags.NO_VIEW))) {
        flags |= PdfAnnotationFlags.PRINT
        mod.FPDFAnnot_SetFlags(annot, flags)
      }
      if (flags & PdfAnnotationFlags.PRINT && !mod.EPDFAnnot_HasAppearanceStream(annot, AppearanceMode.Normal)) mod.EPDFAnnot_GenerateAppearance(annot)
    } finally {
      mod.FPDFPage_CloseAnnot(annot)
    }
  }
}

/**
 * The pages with marks that have their resources from the page tree, by object number. PDFium gives a
 * page it flattens resources of its own, which hide those: its fonts, pictures and layers would be lost.
 */
async function borrowedResources(docPtr: number, bytes: Uint8Array): Promise<number[]> {
  const marked: number[] = []
  for (let i = mod.FPDF_GetPageCount(docPtr) - 1; i >= 0; i--) if (mod.EPDFPage_GetAnnotCountRaw(docPtr, i)) marked.push(mod.EPDFDoc_GetPageObjectNumberByIndex(docPtr, i))
  const pdf = marked.length ? await reader(bytes, openPassword).catch(() => null) : null
  const out: number[] = []
  for (const num of pdf ? marked : []) {
    const page = await pdf!.get({ r: num })
    if (isDict(page) && !page.has('Resources')) out.push(num)
  }
  return out
}

/**
 * Open a saved snapshot as a second document, bake every page's annotations and form fields
 * into its content (what prints, plus marks shown on screen; hidden ones go), and save that.
 * The open document is untouched.
 */
async function flatten(saved?: ArrayBuffer, shown: Layers = {}): Promise<ArrayBuffer> {
  const bytes = saved ?? (await save())
  let copy = await task(engine.openDocumentBuffer({ id: FLAT_ID, content: bytes }, { password: openPassword }))
  const borrowed = await borrowedResources(internals.cache.getContext(FLAT_ID)!.docPtr, new Uint8Array(bytes))
  const keeps = await anyLayers()
  if (keeps || borrowed.length) {
    let raw = saveDocument(internals.cache.getContext(FLAT_ID)!.docPtr)
    await task(engine.closeDocument(copy))
    if (borrowed.length) raw = ownResources(raw, borrowed)
    // The copy keeps the layers as they are on screen, and marks in hidden ones aren't made part of the page.
    const pdf = keeps ? await reader(raw, openPassword) : null
    if (pdf) raw = await keepLayers(raw, pdf, shown)
    copy = await task(engine.openDocumentBuffer({ id: FLAT_ID, content: raw.slice().buffer }, { password: openPassword }))
  }
  try {
    const c = internals.cache.getContext(FLAT_ID)
    if (!c) throw new Error('Couldn’t make the copy')
    for (let i = 0; i < copy.pageCount; i++) {
      // Read the page dictionary first. PDFium has nothing to flatten without annotations.
      if (mod.EPDFPage_GetAnnotCountRaw(c.docPtr, i) === 0) continue
      const pc = c.acquirePage(i)
      try {
        printShownMarks(pc.pagePtr)
        // A page with nothing to flatten reports NothingToDo, which is fine.
        if (mod.FPDFPage_Flatten(pc.pagePtr, PdfPageFlattenFlag.Print) === PdfPageFlattenResult.Fail) throw new Error(`Couldn’t flatten page ${i + 1}`)
      } finally {
        pc.release()
      }
    }
    c.pageCache.forceReleaseAll()
    return trimmed(saveDocument(c.docPtr))
  } finally {
    await task(engine.closeDocument(copy)).catch(() => {})
  }
}

// ── Message loop

const api: { [M in Method]: (...args: never[]) => unknown } = {
  open,
  render,
  renderGrayscale,
  glyphs,
  pageTextStats,
  pageTextStatsBatch,
  documentTextStats,
  layout,
  annotations,
  formFields,
  createAnnotation,
  updateAnnotation,
  removeAnnotation,
  restoreAnnotation,
  setNote,
  addReply,
  addComment,
  removeMarks,
  restoreMarks,
  setField,
  drawField,
  drawText,
  search: searchPage,
  searchBatch,
  outline,
  rotate,
  move,
  duplicate,
  insertBlank,
  insertPdf,
  insertPdfs,
  deletePages,
  restorePages,
  extract,
  attachments,
  attachment: readAttachment,
  hasLayers: anyLayers,
  layers,
  switchLayers,
  save,
  flatten,
  memory: () => heap().HEAPU8.length,
} satisfies { [M in Method]: (...args: Parameters<Api[M]>) => ReturnType<Api[M]> | Promise<ReturnType<Api[M]>> }

/** What changes the open document, so a copy of it made before is out of date (switchedView). */
const CHANGES = new Set<Method>(['createAnnotation', 'updateAnnotation', 'removeAnnotation', 'restoreAnnotation', 'setNote', 'addReply', 'addComment', 'removeMarks', 'restoreMarks', 'setField', 'drawField', 'drawText', 'rotate', 'move', 'duplicate', 'insertBlank', 'insertPdf', 'insertPdfs', 'deletePages', 'restorePages'])

/** What's told which marks by the names they have on a page, so that has to have named them: it can be the first thing asked once the file is open again. */
const BY_NAME = new Set<Method>(['updateAnnotation', 'removeAnnotation', 'setNote', 'addReply', 'removeMarks', 'restoreMarks', 'setField', 'drawField'])

/** Requests can arrive before the boot message (the module compiles meanwhile); they wait for it. */
let startBoot!: (msg: Boot) => void
/** Once PDFium's start is under way, which leaves the worker time for other things. */
let underWay!: () => void
const starting = new Promise<void>((resolve) => (underWay = resolve))
const ready = new Promise<void>((resolve, reject) => {
  startBoot = (msg) => {
    void boot(msg).then(resolve, reject)
    underWay()
  }
})
ready.catch((err) => console.error('PDFium failed to start', err))
const queue: { id: number; method: Method; args: unknown[]; priority: number }[] = []
let running = false
/**
 * Recognizing text, and looking for text without a font, wait until no page has been asked to be
 * drawn for this long. Drawing a page to recognize it can take a second, and once started it can't
 * be stopped, so starting one between two pages of a scroll would leave the next page blank until
 * it's done.
 */
const QUIET_MS = 600
/** But it doesn't wait longer than this, so reading on and on doesn't hold it back for good. */
const OCR_WAITS_AT_MOST_MS = 5000
let lastDrawing = -Infinity
/** When recognizing text first waited, since it last ran. */
let ocrWaitingSince: number | null = null
let quietTimer: ReturnType<typeof setTimeout> | undefined
// Yield between requests through a message channel (setTimeout would add 4 ms each time).
const tick = new MessageChannel()
let ticking = false
tick.port1.onmessage = () => {
  ticking = false
  void runNext()
}
/**
 * Only one at a time: WebKit delivers every one that's been sent before the next request, so with
 * one for each thumbnail asked for, a page scrolled to waited for all of them.
 */
function nextSoon() {
  if (ticking) return
  ticking = true
  tick.port2.postMessage(0)
}

async function runNext() {
  if (running || !(queue.length || blankTodo.size)) return
  running = true
  await ready.catch(() => {})
  if (!queue.length && !blankTodo.size) {
    // Everything waiting was cancelled meanwhile.
    running = false
    return
  }
  let best = 0
  for (let i = 1; i < queue.length; i++) if (queue[i].priority < queue[best].priority) best = i
  if (!(queue[best]?.priority < Priority.ocr)) {
    // Text to recognize, or pages to look at for text without a font: not while others are being shown.
    const now = performance.now()
    if (queue.length) ocrWaitingSince ??= now
    const latest = queue.length ? ocrWaitingSince! + OCR_WAITS_AT_MOST_MS : Infinity
    const wait = Math.min(lastDrawing + QUIET_MS, latest) - now
    if (wait > 0) {
      running = false
      clearTimeout(quietTimer)
      quietTimer = setTimeout(nextSoon, wait)
      return
    }
    if (blankTodo.size && now < latest) {
      lookForBlanks()
      running = false
      nextSoon()
      return
    }
    ocrWaitingSince = null
  }
  const [req] = queue.splice(best, 1)
  if (!queue.some((q) => q.priority >= Priority.ocr)) ocrWaitingSince = null
  const response: Response = { id: req.id }
  const transfer: Transferable[] = []
  try {
    await ready
    if (fontsReady && req.method !== 'open') {
      await fontsReady
      fontsReady = null
    }
    if (CHANGES.has(req.method)) edits++
    if (BY_NAME.has(req.method)) nameMarks(req.args[0] as number)
    const result = await (api[req.method] as (...a: unknown[]) => unknown)(...req.args)
    response.result = result
    if (result instanceof ArrayBuffer) transfer.push(result)
    else if (result && typeof result === 'object' && 'codes' in result) {
      const g = result as PageGlyphs
      transfer.push(g.codes.buffer, g.boxes.buffer, g.flags.buffer, ...(g.order ? [g.order.buffer] : []))
    } else if (result && typeof result === 'object' && 'bands' in result) {
      for (const band of (result as Bitmap).bands) transfer.push((band.image ?? band.data)!)
    } else if (result && typeof result === 'object' && 'data' in result && result.data instanceof ArrayBuffer) {
      transfer.push(result.data)
    } else if (result && typeof result === 'object' && 'pictures' in result) {
      for (const picture of (result as PageLayout).pictures) transfer.push(picture.data)
    }
  } catch (err) {
    const e = err as Error & { code?: number }
    // A WebAssembly trap's own text ("Out of bounds memory access") means nothing to a reader.
    if (err instanceof WebAssembly.RuntimeError) console.error(`PDFium ${req.method}`, err)
    const message = err instanceof WebAssembly.RuntimeError ? 'Writan’s PDF engine failed on this document.' : e.message || String(err)
    response.error = { message, code: e.code }
  }
  if (undrawnNow.length) {
    response.undrawn = undrawnNow
    undrawnNow = []
  }
  self.postMessage(response, transfer)
  running = false
  if (queue.length || blankTodo.size) nextSoon()
}

self.onmessage = (e: MessageEvent<Request | Boot | FontAnswer>) => {
  const msg = e.data
  if ('boot' in msg) {
    startBoot(msg)
    return
  }
  if ('answer' in msg) {
    fontAnswers.get(msg.answer)?.(msg)
    fontAnswers.delete(msg.answer)
    return
  }
  if ('cancel' in msg) {
    const i = queue.findIndex((q) => q.id === msg.cancel)
    if (i !== -1) {
      queue.splice(i, 1)
      self.postMessage({ id: msg.cancel, error: { message: 'cancelled', code: -1 } } satisfies Response)
    }
    return
  }
  queue.push(msg)
  // Reading and finding its fonts goes on while PDFium starts.
  if (msg.method === 'open' && msg.args[0] instanceof ArrayBuffer) {
    const [bytes, password] = msg.args
    void starting.then(() => {
      if (!scanned.has(bytes)) void scanFor(bytes, String(password ?? ''))
    })
  }
  if (msg.method === 'render' && msg.priority < Priority.thumbnails) lastDrawing = performance.now()
  nextSoon()
}

async function boot({ module, wasmUrl }: Boot) {
  const overrides: Record<string, unknown> = {}
  if (module) {
    overrides.instantiateWasm = (imports: WebAssembly.Imports, done: (instance: WebAssembly.Instance, module: WebAssembly.Module) => void) => {
      void WebAssembly.instantiate(module, imports).then((instance) => done(instance, module))
      return {}
    }
  } else {
    overrides.wasmBinary = await (await fetch(wasmUrl)).arrayBuffer()
  }
  mod = await init(overrides)
  engine = new PdfiumNative(mod, { fontFallback: null })
  internals = engine as unknown as NativeInternals
  // Open pages keep their decoded images; let them go soon after use. Six cover the pages on screen
  // and one either side at the usual zooms.
  internals.cache.updateConfig({ maxPagesPerDocument: 6, pageTtl: 2000 })
}
