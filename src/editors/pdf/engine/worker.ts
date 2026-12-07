/// <reference lib="webworker" />
// One PDFium (WebAssembly) instance per open PDF. Requests are queued by priority, so drawing
// the visible pages always comes before thumbnails or search, and the editor can cancel work
// for pages that scrolled away before it starts.

import { PdfiumNative } from '@embedpdf/engines/pdfium'
import type { PdfAnnotationObject, PdfDocumentObject, PdfPageObject, PdfBookmarkObject, PdfLinkTarget, PdfWidgetAnnoObject, Rect } from '@embedpdf/models'
import { AppearanceMode, PDF_FORM_FIELD_FLAG, PDF_FORM_FIELD_TYPE, PdfActionType, PdfAnnotationFlags, PdfAnnotationSubtype, PdfPageFlattenFlag, PdfPageFlattenResult, PdfZoomMode } from '@embedpdf/models'
import { init } from '@embedpdf/pdfium'
import { mergeBoxes, overlaps, unionBox } from './boxes'
import { canDrawPhotos, compose, drawPhoto, forgetPhotos, jpegFacts, jpegStreams, plainImageStream, type JpegStream, type Matrix, type Photo } from './photo'
import { Priority } from './protocol'
import { searchFold } from './searchText'
import type { Annot, Api, Band, Bitmap, Boot, Box, DocMeta, Field, GrayBitmap, LayoutFragment, LayoutPicture, LayoutSpan, Method, OpenResult, OutlineItem, PageInfo, PageLayout, PageTextStats, Request, Response, TextRun } from './protocol'

type Module = Awaited<ReturnType<typeof init>>

interface PageCtx {
  pagePtr: number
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
const deletedPages = new Map<number, { at: number[]; trashIndices: number[] }>()
/** `turns` is how Writan turned a deleted FreeText note's text (see writanTurns), so undo draws it the same way. */
const removedAnnots = new Map<number, { page: number; annot: PdfAnnotationObject; appearance: ArrayBuffer | null; turns: number }>()

const ctx = () => {
  const c = internals.cache.getContext(DOC_ID)
  if (!c) throw new Error('No document is open')
  return c
}
/** Page dictionaries' object numbers → current index. Requests name pages this way, so a render
 *  queued before a page moved still draws the right page. */
let byKey = new Map<number, number>()
const page = (key: number) => {
  const index = byKey.get(key)
  const p = index === undefined ? undefined : doc?.pages[index]
  if (!p) throw Object.assign(new Error('That page is gone'), { code: -1 })
  return p
}
const indexOf = (key: number) => page(key).index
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

/**
 * embedpdf converts coordinates from the CropBox's corner, but PDFium shows only the part of
 * the CropBox inside the MediaBox. Where a CropBox reaches past the MediaBox, give embedpdf
 * that part, or annotation boxes sit off from what the page draws.
 */
function visibleCrop(p: PdfPageObject): PdfPageObject {
  const media = p.boxes?.media
  const crop = p.boxes?.crop
  if (!media || !crop) return p
  const left = Math.max(Math.min(crop.left, crop.right), Math.min(media.left, media.right))
  const right = Math.min(Math.max(crop.left, crop.right), Math.max(media.left, media.right))
  const bottom = Math.max(Math.min(crop.bottom, crop.top), Math.min(media.bottom, media.top))
  const top = Math.min(Math.max(crop.bottom, crop.top), Math.max(media.bottom, media.top))
  if (!(right > left && top > bottom)) return p
  if (left === crop.left && right === crop.right && bottom === crop.bottom && top === crop.top) return p
  return { ...p, boxes: { ...p.boxes!, crop: { left, top, right, bottom } } }
}

function setPages(pages: PdfPageObject[]) {
  pages = pages.map(visibleCrop)
  doc!.pages = pages
  doc!.pageCount = pages.length
  byKey = new Map(pages.map((p) => [p.objectNumber || -1 - p.index, p.index]))
}

const info = (p: PdfPageObject): PageInfo => ({ width: p.size.width, height: p.size.height, rotation: p.rotation, key: p.objectNumber || -1 - p.index })

// ── Rendering

let hasForms = false

function openForm(pagePtr: number) {
  const info = mod.PDFiumExt_OpenFormFillInfo()
  const handle = mod.PDFiumExt_InitFormFillEnvironment(ctx().docPtr, info)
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

async function render(key: number, scale: number, rect: Box | null): Promise<Bitmap> {
  const p = page(key)
  const r = rect ?? { x: 0, y: 0, w: p.size.width, h: p.size.height }
  const width = Math.max(1, Math.round(r.w * scale))
  const height = Math.max(1, Math.round(r.h * scale))
  const sx = width / r.w
  const sy = height / r.h
  const photo = await drawnPhoto(key, p, width, height, [sx, 0, 0, sy, -sx * r.x, -sy * r.y])
  if (photo) return { width, height, bands: [{ y: 0, height, image: photo.transferToImageBitmap() }] }
  const bandRows = Math.max(1, Math.min(height, Math.floor(BAND_PIXELS / width)))
  const stride = width * 4
  const pc = ctx().acquirePage(p.index)
  const buffer = scratch(stride * bandRows)
  const matrix = scratch(24)
  const clip = scratch(16)
  const bands: Band[] = []
  // Filled-in form values are drawn by the form layer, not the page's annotations.
  const form = hasForms ? openForm(pc.pagePtr) : null
  try {
    for (let y = 0; y < height; y += bandRows) {
      const rows = Math.min(bandRows, height - y)
      const bitmap = mod.FPDFBitmap_CreateEx(width, rows, 4 /* BGRA */, buffer, stride)
      try {
        mod.FPDFBitmap_FillRect(bitmap, 0, 0, width, rows, 0xffffffff)
        // Display points → device pixels. PDFium applies the page's own rotation first.
        new Float32Array(heap().HEAPF32.buffer, matrix, 6).set([sx, 0, 0, sy, -sx * r.x, -sy * r.y - y])
        new Float32Array(heap().HEAPF32.buffer, clip, 4).set([0, 0, width, rows])
        // FPDF_ANNOT | FPDF_REVERSE_BYTE_ORDER (RGBA, as canvases want it) | FPDF_RENDER_LIMITEDIMAGECACHE
        mod.FPDF_RenderPageBitmapWithMatrix(bitmap, pc.pagePtr, matrix, clip, 0x01 | 0x10 | 0x200)
        if (form) mod.FPDF_FFLDraw(form.handle, bitmap, pc.pagePtr, Math.round(-sx * r.x), Math.round(-sy * r.y - y), Math.round(p.size.width * sx), Math.round(p.size.height * sy), 0, 0x01 | 0x10)
      } finally {
        mod.FPDFBitmap_Destroy(bitmap)
      }
      const view = new Uint8ClampedArray(heap().HEAPU8.buffer, buffer, stride * rows)
      let image: ImageBitmap | undefined
      if (canMakeBitmaps) image = await createImageBitmap(new ImageData(view, width, rows)).catch(() => undefined)
      bands.push(image ? { y, height: rows, image } : { y, height: rows, data: view.slice().buffer })
    }
    return { width, height, bands }
  } finally {
    form?.close()
    free(buffer)
    free(matrix)
    free(clip)
    pc.release()
  }
}

/** Render directly to 8-bit grayscale in the worker so OCR avoids main-thread canvas readback. */
async function renderGrayscale(key: number, scale: number, rect: Box | null): Promise<GrayBitmap> {
  const p = page(key)
  const r = rect ?? { x: 0, y: 0, w: p.size.width, h: p.size.height }
  const width = Math.max(1, Math.round(r.w * scale))
  const height = Math.max(1, Math.round(r.h * scale))
  const sx = width / r.w
  const sy = height / r.h
  const photo = await drawnPhoto(key, p, width, height, [sx, 0, 0, sy, -sx * r.x, -sy * r.y])
  if (photo) {
    const rgba = photo.getContext('2d')!.getImageData(0, 0, width, height).data
    photo.width = photo.height = 0
    const gray = new Uint8Array(width * height)
    for (let i = 0, src = 0; i < gray.length; i++, src += 4) gray[i] = (77 * rgba[src] + 150 * rgba[src + 1] + 29 * rgba[src + 2] + 128) >> 8
    return { width, height, data: gray.buffer }
  }
  const bandRows = Math.max(1, Math.min(height, Math.floor(BAND_PIXELS / width)))
  const stride = width * 4
  const pc = ctx().acquirePage(p.index)
  const buffer = scratch(stride * bandRows)
  const matrix = scratch(24)
  const clip = scratch(16)
  const gray = new Uint8Array(width * height)
  const form = hasForms ? openForm(pc.pagePtr) : null
  try {
    for (let y = 0; y < height; y += bandRows) {
      const rows = Math.min(bandRows, height - y)
      const bitmap = mod.FPDFBitmap_CreateEx(width, rows, 4 /* BGRA */, buffer, stride)
      try {
        mod.FPDFBitmap_FillRect(bitmap, 0, 0, width, rows, 0xffffffff)
        new Float32Array(heap().HEAPF32.buffer, matrix, 6).set([sx, 0, 0, sy, -sx * r.x, -sy * r.y - y])
        new Float32Array(heap().HEAPF32.buffer, clip, 4).set([0, 0, width, rows])
        mod.FPDF_RenderPageBitmapWithMatrix(bitmap, pc.pagePtr, matrix, clip, 0x01 | 0x10 | 0x200)
        if (form) mod.FPDF_FFLDraw(form.handle, bitmap, pc.pagePtr, Math.round(-sx * r.x), Math.round(-sy * r.y - y), Math.round(p.size.width * sx), Math.round(p.size.height * sy), 0, 0x01 | 0x10)
      } finally {
        mod.FPDFBitmap_Destroy(bitmap)
      }
      const rgba = heap().HEAPU8
      const pixels = width * rows
      let dst = y * width
      let src = buffer
      for (let i = 0; i < pixels; i++, src += 4) {
        gray[dst++] = (77 * rgba[src] + 150 * rgba[src + 1] + 29 * rgba[src + 2] + 128) >> 8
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

/** Lines of text with their positions, for the invisible layer that makes text selectable. */
function text(key: number): TextRun[] {
  const p = page(key)
  const pc = ctx().acquirePage(p.index)
  try {
    const tp = pc.getTextPage()
    const count = mod.FPDFText_CountChars(tp)
    const rect = scratch(16)
    const runs: TextRun[] = []
    let run: { text: string; map: number[]; x0: number; y0: number; x1: number; y1: number; lastX: number; lastLeft: number; vertical: boolean; rtl: boolean } | null = null
    const flush = () => {
      if (run && run.text.trim()) {
        runs.push({
          text: run.text.trimEnd(),
          map: run.map.slice(0, run.text.trimEnd().length),
          box: { x: run.x0, y: run.y0, w: run.x1 - run.x0, h: run.y1 - run.y0 },
          vertical: run.vertical || undefined,
        })
      }
      run = null
    }
    for (let i = 0; i < count; i++) {
      const code = mod.FPDFText_GetUnicode(tp, i)
      // Control characters (common in OCR text) have no glyph, and WebKit hunts through every
      // font for one each time it paints them.
      if (code === 0xfffe || code === 0xfffd || (code < 0x20 && code !== 13 && code !== 10) || (code >= 0x7f && code < 0xa0)) continue
      if (code === 13 || code === 10) {
        flush()
        continue
      }
      const ch = String.fromCodePoint(code)
      const hasBox = mod.FPDFText_GetLooseCharBox(tp, i, rect)
      let box: Box | null = null
      if (hasBox) {
        const l = getF(rect)
        const t = getF(rect + 4)
        const r = getF(rect + 8)
        const b = getF(rect + 12)
        if (r > l && t > b) {
          const a = internals.convertPagePointToDevicePoint(doc!, p, { x: l, y: t })
          const c = internals.convertPagePointToDevicePoint(doc!, p, { x: r, y: b })
          box = { x: Math.min(a.x, c.x), y: Math.min(a.y, c.y), w: Math.abs(c.x - a.x), h: Math.abs(c.y - a.y) }
        }
      }
      if (!box) {
        // Spaces (often generated by PDFium between words) have no box; keep them inside the run.
        if (run && /\s/.test(ch)) {
          run.text += ' '
          run.map.push(i)
        }
        continue
      }
      if (run) {
        const h = run.vertical ? run.x1 - run.x0 : run.y1 - run.y0
        const midY = box.y + box.h / 2
        const sameLine = run.vertical
          ? Math.abs(box.x + box.w / 2 - (run.x0 + run.x1) / 2) < h * 0.5 && box.y >= run.y1 - h
          : run.rtl
            ? !/[A-Za-z0-9]/.test(ch) && midY > run.y0 && midY < run.y1 && box.x + box.w <= run.lastX + h * 0.5 && run.x0 - (box.x + box.w) < h * 3
            : // The letters of a ligature (fi, ffi) each get the whole ligature's box.
              midY > run.y0 && midY < run.y1 && (box.x >= run.lastX - h * 0.5 || (Math.abs(box.x - run.lastLeft) < h * 0.05 && Math.abs(box.x + box.w - run.lastX) < h * 0.05)) && box.x - run.x1 < h * 3
        if (!sameLine) {
          // A single character can't tell us the direction yet; a second one straight below makes it vertical,
          // and a short non-LTR prefix moving leftward makes it right-to-left.
          const below = run.text.length === 1 && Math.abs(box.x - run.x0) < box.w * 0.5 && box.y >= run.y1 - 1
          const toLeft =
            !run.vertical &&
            !/[A-Za-z0-9]/.test(ch) &&
            run.text.length <= 3 &&
            midY > run.y0 &&
            midY < run.y1 &&
            box.x + box.w <= run.x0 + h * 0.5 &&
            run.x0 - (box.x + box.w) < h * 3
          if (below) run.vertical = true
          else if (toLeft) run.rtl = true
          else flush()
        } else if (run.rtl && run.x0 - (box.x + box.w) > h * 0.3 && !/\s$/.test(run.text) && !/\s/.test(ch)) {
          run.text += ' '
          run.map.push(i)
        } else if (!run.vertical && !run.rtl && box.x - run.x1 > h * 0.3 && !/\s$/.test(run.text) && !/\s/.test(ch)) {
          run.text += ' '
          run.map.push(i)
        }
      }
      if (!run) run = { text: '', map: [], x0: box.x, y0: box.y, x1: box.x + box.w, y1: box.y + box.h, lastX: box.x, lastLeft: box.x, vertical: false, rtl: false }
      run.text += ch
      // One entry per UTF-16 unit, so characters outside the BMP take two.
      for (let u = 0; u < ch.length; u++) run.map.push(i)
      run.x0 = Math.min(run.x0, box.x)
      run.y0 = Math.min(run.y0, box.y)
      run.x1 = Math.max(run.x1, box.x + box.w)
      run.y1 = Math.max(run.y1, box.y + box.h)
      run.lastX = run.rtl ? box.x : box.x + box.w
      run.lastLeft = box.x
    }
    flush()
    free(rect)
    // Printer's marks and the like outside the visible page aren't part of what you can read.
    const { width, height } = p.size
    return runs.filter((r) => r.box.x < width && r.box.y < height && r.box.x + r.box.w > 0 && r.box.y + r.box.h > 0)
  } finally {
    pc.release()
  }
}

function statsForIndex(index: number): PageTextStats {
  const pc = ctx().acquirePage(index)
  try {
    const tp = pc.getTextPage()
    const count = mod.FPDFText_CountChars(tp)
    let nonWhitespaceCount = 0
    for (let i = 0; i < count; i++) {
      const code = mod.FPDFText_GetUnicode(tp, i)
      if (code > 0x20 && code !== 0xfeff && code !== 0xfffe && code !== 0xfffd && !(code >= 0x7f && code < 0xa0)) {
        nonWhitespaceCount++
        if (nonWhitespaceCount >= 1500) break
      }
    }
    // A page full of text isn't a scan to read (if it is one, it already has its text).
    const imageCoverage = nonWhitespaceCount < 1500 ? pictureCoverage(pc.pagePtr) : 0
    // Scans often carry a little real text (a page number, a "downloaded from" line): measure how
    // much of the page it takes up, which only matters on a page that is mostly a picture.
    const textCoverage = imageCoverage >= 0.3 && nonWhitespaceCount >= 10 ? textArea(tp, count, pc.pagePtr) : 0
    return { index, charCount: count, nonWhitespaceCount, imageCoverage, textCoverage }
  } finally {
    pc.release()
  }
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
    out.push(statsForIndex(page(key).index))
  }
  return out
}

function documentTextStats(): PageTextStats[] {
  const count = doc?.pages.length ?? 0
  const stats: PageTextStats[] = []
  for (let i = 0; i < count; i++) stats.push(statsForIndex(i))
  return stats
}

function textBoxes(key: number, start: number, count: number): Box[] {
  const p = page(key)
  const pc = ctx().acquirePage(p.index)
  const l = scratch(8)
  const t = scratch(8)
  const r = scratch(8)
  const b = scratch(8)
  try {
    const tp = pc.getTextPage()
    const n = mod.FPDFText_CountRects(tp, start, count)
    const boxes: Box[] = []
    for (let i = 0; i < n; i++) {
      if (!mod.FPDFText_GetRect(tp, i, l, t, r, b)) continue
      const a = internals.convertPagePointToDevicePoint(doc!, p, { x: getD(l), y: getD(t) })
      const c = internals.convertPagePointToDevicePoint(doc!, p, { x: getD(r), y: getD(b) })
      boxes.push({ x: Math.min(a.x, c.x), y: Math.min(a.y, c.y), w: Math.abs(c.x - a.x), h: Math.abs(c.y - a.y) })
    }
    return boxes
  } finally {
    ;[l, t, r, b].forEach(free)
    pc.release()
  }
}

// ── Layout, for converting a page to Word

const RTL_CHAR = /[֐-ࣿיִ-﷿ﹰ-﻿]/
const LTR_CHAR = /[A-Za-z0-9À-ɏͰ-ϿЀ-ӿ]/
const BOLD_NAME = /bold|black|heavy|semibold|demibold|demi\b|extrabold|ultrabold/i
const ITALIC_NAME = /italic|oblique|kursiv/i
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
}

interface FontStyle {
  font?: string
  bold: boolean
  italic: boolean
  invisible: boolean
}

/** A family name from a PDF font's name: `ABCDEF+TimesNewRomanPS-BoldMT` is Times New Roman. */
function cleanFontName(raw: string): string | undefined {
  let name = raw.replace(/^[A-Z]{6}\+/, '').trim()
  if (!name || /^(foxit|chrome)/i.test(name)) return undefined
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
  const known = cleanFontName(base)
  return {
    font: (known && Object.values(KNOWN_FONTS).includes(known) ? known : cleanFontName(family)) ?? known,
    // Fill-and-stroke thickens the letters: how PDFs fake bold.
    bold: weight >= 600 || BOLD_NAME.test(base) || BOLD_NAME.test(family) || (flags & (1 << 18)) !== 0 || mode === 2,
    italic: ITALIC_NAME.test(base) || ITALIC_NAME.test(family) || (flags & 64) !== 0 || angle !== 0,
    invisible,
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

async function layout(key: number, withPictures: boolean): Promise<PageLayout> {
  const p = page(key)
  const links = (await annotations(key).catch(() => [] as Annot[])).flatMap((a) => (a.link?.url ? [{ box: a.box, url: a.link.url }] : []))
  const pc = ctx().acquirePage(p.index)
  const rect = scratch(16)
  const point = scratch(16)
  const rgba = scratch(16)
  const matrix = scratch(24)
  try {
    const tp = pc.getTextPage()
    const count = mod.FPDFText_CountChars(tp)
    const styles = new Map<number, FontStyle>()
    const fragments: PageLayout['fragments'] = []
    // Text reads upright on screen when it's turned back against the page's own turn (PDFium
    // measures the character's angle the other way round from the page's /Rotate).
    const upright = (-p.rotation * Math.PI) / 2
    type Building = { x0: number; y0: number; x1: number; y1: number; baseline: number; size: number; rtl: boolean; spans: LayoutSpan[]; lastLeft: number; lastRight: number; key: string; invisible: boolean }
    let frag: Building | null = null
    let pendingSpace = false
    const flush = () => {
      if (frag) {
        const last = frag.spans[frag.spans.length - 1]
        if (last) last.text = last.text.trimEnd()
        const spans = frag.spans.filter((s) => s.text)
        if (spans.some((s) => s.text.trim())) {
          fragments.push({ x: frag.x0, y: frag.y0, w: frag.x1 - frag.x0, h: frag.y1 - frag.y0, baseline: frag.baseline, size: frag.size, rtl: frag.rtl, spans, ...(frag.invisible ? { invisible: true } : {}) })
        }
      }
      frag = null
    }
    for (let i = 0; i < count; i++) {
      const code = mod.FPDFText_GetUnicode(tp, i)
      if (code === 13 || code === 10 || code === 32 || code === 0xa0 || code === 9 || code === 0x3000) {
        pendingSpace = true
        continue
      }
      // PDFium reports a hyphen that ends a line as 2: a word broken across lines, or a hyphenated one.
      if (code === 0xfffe || code === 0xfffd || code === 0xfeff || (code < 0x20 && code !== 2) || (code >= 0x7f && code < 0xa0)) continue
      const ch = code === 2 ? '-' : String.fromCodePoint(code)
      if (/\s/.test(ch)) {
        pendingSpace = true
        continue
      }
      if (!mod.FPDFText_GetLooseCharBox(tp, i, rect)) continue
      const [l, t, r, b] = [getF(rect), getF(rect + 4), getF(rect + 8), getF(rect + 12)]
      if (!(r > l && t > b)) continue
      const box = displayBox(p, l, b, r, t)
      if (box.x > p.size.width || box.y > p.size.height || box.x + box.w < 0 || box.y + box.h < 0) continue
      const angle = mod.FPDFText_GetCharAngle(tp, i)
      if (angle >= 0) {
        const turn = (((angle - upright) % (2 * Math.PI)) + 2 * Math.PI) % (2 * Math.PI)
        if (Math.min(turn, 2 * Math.PI - turn) > 0.2) continue
      }
      let baseline = box.y + box.h * 0.8
      if (mod.FPDFText_GetCharOrigin(tp, i, point, point + 8)) {
        baseline = internals.convertPagePointToDevicePoint(doc!, p, { x: getD(point), y: getD(point + 8) }).y
      }
      // The font's size is set before the text's matrix scales it (Word writes size 1, scaled 12 times).
      let size = mod.FPDFText_GetFontSize(tp, i)
      if (mod.FPDFText_GetMatrix(tp, i, matrix)) {
        const scale = Math.hypot(getF(matrix + 8), getF(matrix + 12))
        if (scale > 0) size *= scale
      }
      if (!(size > 0) || size > box.h * 3 || size < box.h * 0.4) size = box.h / 1.2
      const obj = mod.FPDFText_GetTextObject(tp, i)
      let style = styles.get(obj)
      if (!style) styles.set(obj, (style = textStyle(obj)))
      let color: string | undefined
      if (!style.invisible && mod.FPDFText_GetFillColor(tp, i, rgba, rgba + 4, rgba + 8, rgba + 12)) {
        const [cr, cg, cb] = [0, 4, 8].map((o) => mod.pdfium.getValue(rgba + o, 'i32') & 0xff)
        color = ((1 << 24) | (cr << 16) | (cg << 8) | cb).toString(16).slice(1).toUpperCase()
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
        const sameLine = Math.abs(baseline - f.baseline) < 0.35 * s || (cy > f.y0 && cy < f.y1)
        const ligature = Math.abs(box.x - f.lastLeft) < box.h * 0.05 && Math.abs(box.x + box.w - f.lastRight) < box.h * 0.05
        const forward = box.x >= f.lastRight - 0.5 * s && box.x - f.lastRight < 0.8 * s
        const backward = box.x + box.w <= f.lastLeft + 0.5 * s && f.lastLeft - (box.x + box.w) < 0.8 * s
        const rtlFlow = f.rtl ? backward || (LTR_CHAR.test(ch) && forward) : forward || (isRtl && backward)
        // Invisible text (a scan's text layer) and visible text never share a fragment.
        if (sameLine && (ligature || rtlFlow) && f.invisible === style.invisible) {
          joined = true
          const gap = ligature ? 0 : backward && (f.rtl || isRtl) ? f.lastLeft - (box.x + box.w) : box.x - f.lastRight
          let span = f.spans[f.spans.length - 1]
          const shifted = Math.abs(baseline - span.baseline) > 0.15 * s
          if (span.text && (spanKey !== f.key || Math.abs(size - span.size) > 0.25 || shifted)) {
            span = { text: '', x: box.x, w: 0, baseline, size, font: style.font, bold: style.bold, italic: style.italic, color, link }
            f.spans.push(span)
            f.key = spanKey
          }
          const prev = f.spans.length > 1 && !span.text ? f.spans[f.spans.length - 2] : span
          if (!ligature && (pendingSpace || gap > 0.25 * s) && !/\s$/.test(prev.text)) span.text = span.text ? `${span.text} ` : ' '
          if (!ligature || !span.text.endsWith(ch)) span.text += ch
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
          f.lastLeft = box.x
          f.lastRight = box.x + box.w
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
          spans: [{ text: ch, x: box.x, w: box.w, baseline, size, font: style.font, bold: style.bold, italic: style.italic, color, link }],
          lastLeft: box.x,
          lastRight: box.x + box.w,
          key: spanKey,
          invisible: style.invisible,
        }
      }
      pendingSpace = false
    }
    flush()

    // Lines, pictures and drawings.
    const rules: Box[] = []
    const images: { box: Box; scale: number }[] = []
    const shapes: { box: Box; curved: boolean; parts: number }[] = []
    const others: number[] = []
    const pageBox = { x: 0, y: 0, w: p.size.width, h: p.size.height }
    const seg = scratch(8)
    const bounds = scratch(24)
    const visit = (obj: number, toPage: Matrix, depth: number) => {
      const type = mod.FPDFPageObj_GetType(obj)
      if (type === 5 /* form */) {
        if (depth >= 4 || !mod.FPDFPageObj_GetMatrix(obj, bounds)) return
        const inner = compose(toPage, [0, 4, 8, 12, 16, 20].map((o) => getF(bounds + o)) as Matrix)
        const n = mod.FPDFFormObj_CountObjects(obj)
        for (let i = 0; i < n; i++) visit(mod.FPDFFormObj_GetObject(obj, i), inner, depth + 1)
        return
      }
      if (type !== 3) others.push(obj)
      if ((type !== 2 && type !== 3) || !mod.FPDFPageObj_GetBounds(obj, bounds, bounds + 4, bounds + 8, bounds + 12)) return
      const [l, bt, r, t] = [getF(bounds), getF(bounds + 4), getF(bounds + 8), getF(bounds + 12)]
      const [ma, mb, mc, md, me, mf] = toPage
      const xs = [l * ma + bt * mc + me, r * ma + bt * mc + me, l * ma + t * mc + me, r * ma + t * mc + me]
      const ys = [l * mb + bt * md + mf, r * mb + bt * md + mf, l * mb + t * md + mf, r * mb + t * md + mf]
      const box = displayBox(p, Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys))
      if (!overlaps(box, pageBox)) return
      if (type === 3) {
        if (box.w < 4 || box.h < 4) return
        const px = scratch(8)
        const pixels = mod.FPDFImageObj_GetImagePixelSize(obj, px, px + 4) ? mod.pdfium.getValue(px, 'i32') : 0
        free(px)
        images.push({ box, scale: Math.min(3, Math.max(1.5, pixels / Math.max(1, box.w))) })
        return
      }
      // A path: a rule, a box's sides, or a drawn shape.
      if (!mod.FPDFPath_GetDrawMode(obj, seg, seg + 4)) return
      const filled = mod.pdfium.getValue(seg, 'i32') !== 0
      const stroked = mod.pdfium.getValue(seg + 4, 'i32') !== 0
      if (!filled && !stroked) return
      if (filled && !stroked && mod.FPDFPageObj_GetFillColor(obj, seg, seg + 4, rgba, rgba + 4)) {
        const white = [seg, seg + 4, rgba].every((ptr) => (mod.pdfium.getValue(ptr, 'i32') & 0xff) >= 250)
        if (white) return
      }
      if ((box.h <= 2.5 && box.w >= 4) || (box.w <= 2.5 && box.h >= 4)) {
        rules.push(box)
        return
      }
      const n = mod.FPDFPath_CountSegments(obj)
      let curved = false
      let slanted = false
      let parts = 0
      let px: number | null = null
      let py = 0
      for (let i = 0; i < n && !(curved && slanted); i++) {
        const s = mod.FPDFPath_GetPathSegment(obj, i)
        const kind = mod.FPDFPathSegment_GetType(s)
        if (kind === 1) curved = true
        if (kind === 2) parts++
        if (!mod.FPDFPathSegment_GetPoint(s, rect, rect + 4)) continue
        const [x, y] = [getF(rect), getF(rect + 4)]
        if (kind === 0 && px !== null && Math.abs(x - px) > 0.5 && Math.abs(y - py) > 0.5) slanted = true
        px = x
        py = y
      }
      if (curved || slanted) shapes.push({ box, curved: true, parts: 1 })
      // Coloured blocks: a chart's bars, often in one path (or a table's shading, which has its text inside).
      else if (filled && box.w > 2.5 && box.h > 2.5) shapes.push({ box, curved: false, parts: Math.max(1, parts) })
      if (!curved && !slanted && stroked && n <= 6 && box.w > 4 && box.h > 4) {
        rules.push({ x: box.x, y: box.y, w: box.w, h: 0.5 }, { x: box.x, y: box.y + box.h - 0.5, w: box.w, h: 0.5 })
        rules.push({ x: box.x, y: box.y, w: 0.5, h: box.h }, { x: box.x + box.w - 0.5, y: box.y, w: 0.5, h: box.h })
      }
    }
    const n = mod.FPDFPage_CountObjects(pc.pagePtr)
    for (let i = 0; i < n; i++) visit(mod.FPDFPage_GetObject(pc.pagePtr, i), [1, 0, 0, 1, 0, 0], 0)
    free(seg)
    free(bounds)

    // Drawings: shapes with curves or slants close together, with little text inside (a
    // chart's labels, not a box of text with rounded corners).
    const pageArea = p.size.width * p.size.height
    const textIn = (box: Box) =>
      fragments.reduce((sum, f) => {
        const inside = f.x + f.w / 2 >= box.x && f.x + f.w / 2 <= box.x + box.w && f.y + f.h / 2 >= box.y && f.y + f.h / 2 <= box.y + box.h
        return inside ? sum + f.spans.reduce((n, s) => n + s.text.length, 0) * f.size * f.size * 0.5 : sum
      }, 0)
    let figures = mergeBoxes(
      // Lines join a chart's bars to its axes; on their own they make no drawing.
      [...shapes.map(({ box, curved, parts }) => ({ box, count: curved ? 1 : 0, blocks: curved ? 0 : parts })), ...rules.map((box) => ({ box, count: 0, blocks: 0 }))],
      8,
      (a, b) => ({ box: unionBox(a.box, b.box), count: a.count + b.count, blocks: a.blocks + b.blocks }),
    ).filter((f) => {
      const area = f.box.w * f.box.h
      const drawn = f.count >= 3 || (f.count >= 1 && area >= 5000) || f.blocks >= 3
      // Words in rows and columns inside shaded blocks are a table's cells, kept as text, not a
      // chart (a bar chart's value labels sit at the heights of its bars, not in rows).
      const within = (b: Box) => b.x + b.w / 2 >= f.box.x && b.x + b.w / 2 <= f.box.x + f.box.w && b.y + b.h / 2 >= f.box.y && b.y + b.h / 2 <= f.box.y + f.box.h
      const table = f.count === 0 && isGrid(fragments.filter(within))
      return area >= 2500 && area <= pageArea * 0.6 && drawn && !table && textIn(f.box) < area * 0.15
    })
    // A chart's tick labels and captions sit just outside its lines: short text close by is part of it.
    // Headings, set larger than the body text, aren't labels.
    const sizes = fragments.map((t) => t.size).sort((a, b) => a - b)
    const bodySize = sizes[Math.floor(sizes.length / 2)] ?? 12
    for (const f of figures) {
      const lines = f.box
      for (const t of fragments) {
        const text = t.spans.reduce((all, sp) => all + sp.text, '').trim()
        if (text.length <= 24 && t.size <= bodySize * 1.1 && overlaps(lines, t, Math.max(6, t.size * 2))) f.box = unionBox(f.box, t)
      }
    }
    // Pictures drawn in strips, or overlapping, are one picture; one inside a drawing is part of it.
    let pictures = mergeBoxes(images, 1, (a, b) => ({ box: unionBox(a.box, b.box), scale: Math.max(a.scale, b.scale) }))
    pictures = pictures.filter((pic) => {
      const figure = figures.findIndex((f) => overlaps(f.box, pic.box))
      if (figure === -1) return true
      figures[figure] = { ...figures[figure], box: unionBox(figures[figure].box, pic.box) }
      return false
    })
    figures = mergeBoxes(figures, 0, (a, b) => ({ box: unionBox(a.box, b.box), count: a.count + b.count, blocks: a.blocks + b.blocks }))

    const out: LayoutPicture[] = []
    if (withPictures) {
      const clipToPage = (b: Box): Box => {
        const x = Math.max(0, b.x)
        const y = Math.max(0, b.y)
        return { x, y, w: Math.min(p.size.width, b.x + b.w) - x, h: Math.min(p.size.height, b.y + b.h) - y }
      }
      const scaleFor = (b: Box, want: number) => Math.max(0.25, Math.min(want, Math.sqrt(MAX_PICTURE_PIXELS / Math.max(1, b.w * b.h))))
      for (const f of figures) {
        const box = clipToPage(f.box)
        if (box.w < 2 || box.h < 2) continue
        out.push({ box, figure: true, ...renderRegion(pc.pagePtr, box, scaleFor(box, 2)) })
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
    return { width: p.size.width, height: p.size.height, fragments, pictures: out, rules }
  } finally {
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

function linkTarget(target: PdfLinkTarget | undefined): Annot['link'] | undefined {
  if (!target) return undefined
  const dest = target.type === 'destination' ? target.destination : target.action.type === PdfActionType.Goto ? target.action.destination : null
  if (dest) {
    const y = dest.zoom.mode === PdfZoomMode.XYZ ? dest.zoom.params.y : undefined
    return { page: dest.pageIndex, y: topFromPdfY(dest.pageIndex, y) }
  }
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
 * embedpdf converts only a rotated rect's origin back to display space and keeps its
 * unrotated size. Undo that for FreeText notes, so selection, moving and resizing use
 * the box the user sees.
 */
function freeTextDisplayRect(p: PdfPageObject, rect: PdfAnnotationObject['rect']): PdfAnnotationObject['rect'] {
  const r = ((p.rotation % 4) + 4) % 4
  const { x, y } = rect.origin
  const { width, height } = rect.size
  if (r === 1) return { origin: { x: x - height, y }, size: { width: height, height: width } }
  if (r === 2) return { origin: { x: x - width, y: y - height }, size: rect.size }
  if (r === 3) return { origin: { x, y: y - width }, size: { width: height, height: width } }
  return rect
}

/** A FreeText note PDFium turns with its page: not flagged NoRotate, which PDFium draws unturned at the rect's top left corner. */
function turnsWithPage(annot: PdfAnnotationObject) {
  return annot.type === PdfAnnotationSubtype.FREETEXT && !annot.flags?.includes('noRotate')
}

/**
 * The display rect embedpdf should store. embedpdf turns all four corners of a rect it
 * writes, but reads a NoRotate note back as its top left corner with the unturned size, the
 * box PDFium draws. Turn that box into the full display rect, so the stored rect keeps its size.
 */
function writtenRect(p: PdfPageObject, annot: PdfAnnotationObject): PdfAnnotationObject {
  if (annot.type !== PdfAnnotationSubtype.FREETEXT || turnsWithPage(annot)) return annot
  return { ...annot, rect: freeTextDisplayRect(p, annot.rect) }
}

async function annotations(key: number): Promise<Annot[]> {
  const p = page(key)
  const list = await task(engine.getPageAnnotations(doc!, p))
  const out: Annot[] = []
  for (const read of list) {
    const raw = turnsWithPage(read) ? { ...read, rect: freeTextDisplayRect(p, read.rect) } : read
    const a: Annot = { id: raw.id, type: raw.type, box: toBox(raw.rect), raw }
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
        fontSize: w.fontSize,
        options: options.map((o) => ({ label: o.label, selected: o.isSelected })),
      }
    }
    out.push(a)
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

const quarterTurns = (r: number) => ((r % 4) + 4) % 4

async function createAnnotation(key: number, annot: PdfAnnotationObject, image: ArrayBuffer | null) {
  const p = page(key)
  forgetPage(key)
  const id = (await task(engine.createPageAnnotation(doc!, p, printable(clean(writtenRect(p, annot), p.index)), (image ? { data: image } : undefined) as never))) as string
  // A new note reads upright on screen, so its text turns with the page.
  if (turnsWithPage(annot)) turnFreeText(p, id, quarterTurns(p.rotation))
  return id
}

/** Run `use` on the page's annotation whose /NM is `id`. Returns undefined when there is none. */
function withAnnot<T>(index: number, id: string, use: (annot: number) => T): T | undefined {
  const pc = ctx().acquirePage(index)
  try {
    for (let i = mod.FPDFPage_GetAnnotCount(pc.pagePtr) - 1; i >= 0; i--) {
      const annot = mod.FPDFPage_GetAnnot(pc.pagePtr, i)
      if (!annot) continue
      try {
        if (annotName(annot) === id) return use(annot)
      } finally {
        mod.FPDFPage_CloseAnnot(annot)
      }
    }
    return undefined
  } finally {
    pc.release()
  }
}

function annotName(annot: number) {
  // The length is in bytes, with the closing zero.
  const len = mod.FPDFAnnot_GetStringValue(annot, 'NM', 0, 0)
  if (len <= 2) return ''
  const buf = scratch(len)
  if (!buf) throw new Error('Out of memory')
  try {
    mod.FPDFAnnot_GetStringValue(annot, 'NM', buf, len)
    return mod.pdfium.UTF16ToString(buf)
  } finally {
    free(buf)
  }
}

/**
 * A FreeText callout: its leader line /CL is stored in page space, so turning the
 * appearance inside a swapped rect drops the leader. Callouts are left as embedpdf draws them.
 */
function isCallout(annot: number) {
  if (mod.EPDFAnnot_GetCalloutLineCount(annot) > 0) return true
  const len = mod.EPDFAnnot_GetIntent(annot, 0, 0)
  if (len <= 0) return false
  const bytes = (len + 1) * 2
  const buf = scratch(bytes)
  if (!buf) throw new Error('Out of memory')
  try {
    mod.EPDFAnnot_GetIntent(annot, buf, bytes)
    return mod.pdfium.UTF16ToString(buf) === 'FreeTextCallout'
  } finally {
    free(buf)
  }
}

/** The /Matrix turnAppearance writes to turn a note's text `turns` quarter turns into its stored rect. */
function turnMatrix(turns: number, l: number, t: number, r: number, b: number) {
  if (turns === 1) return [0, 1, -1, 0, r + b, b - l]
  if (turns === 2) return [-1, 0, 0, -1, l + r, t + b]
  return [0, -1, 1, 0, l - b, t + l]
}

/**
 * The page's quarter turns, 1 to 3, when Writan turned this FreeText note's appearance for
 * the page as it is now: its /Matrix is exactly the one turnAppearance writes for the note's
 * /Rect. Otherwise 0, and embedpdf redraws the note along the page, as on main. That covers
 * unturned pages, imported notes, notes made before the page was turned, callouts, and
 * failed reads.
 */
function writanTurns(p: PdfPageObject, id: string): number {
  const turns = quarterTurns(p.rotation)
  if (!turns) return 0
  try {
    return (
      withAnnot(p.index, id, (annot) => {
        if (isCallout(annot)) return 0
        const m = scratch(24)
        if (!m) throw new Error('Out of memory')
        try {
          const rect = scratch(16)
          if (!rect) throw new Error('Out of memory')
          try {
            if (!mod.EPDFAnnot_GetAPMatrix(annot, 0, m) || !mod.FPDFAnnot_GetRect(annot, rect)) return 0
            const actual = [0, 1, 2, 3, 4, 5].map((i) => getF(m + i * 4))
            const [l, t, r, b] = [0, 1, 2, 3].map((i) => getF(rect + i * 4))
            return turnMatrix(turns, l, t, r, b).every((v, i) => Math.abs(v - actual[i]) < 0.01) ? turns : 0
          } finally {
            free(rect)
          }
        } finally {
          free(m)
        }
      }) ?? 0
    )
  } catch (err) {
    console.warn('Reading how a note is turned failed; it’s drawn along the page', err)
    return 0
  }
}

/** The note's stored /Rect couldn't be put back after a turn, so the change must fail. */
class RectLost extends Error {}

/**
 * The FreeText /Rect is stored in page space, and PDFium generates the appearance inside it
 * along the page. When the note should read along a turned page, the text then wraps into
 * short columns and clips. Fix: on a quarter turn, briefly give the annotation a rect with
 * its width and height swapped, so PDFium lays the text out the way it was typed. Then
 * restore the stored rect and turn the appearance into it with the form's /Matrix. A half
 * turn keeps the rect and only turns the appearance upside down.
 *
 * The turn is best-effort. The note is already created or changed, so a failure here leaves
 * it drawn along the page, as embedpdf drew it, and doesn't throw. Undo history stays whole.
 * The one exception: when the stored rect can't be put back, it throws RectLost, so the
 * change fails and isn't recorded instead of saving the swapped rect.
 */
function turnFreeText(p: PdfPageObject, id: string, turns: number) {
  if (!turns) return
  try {
    withAnnot(p.index, id, (a) => {
      if (!isCallout(a)) turnAppearance(a, turns)
    })
  } catch (err) {
    if (err instanceof RectLost) throw err
    console.warn('Turning a note’s text failed; it is drawn along the page', err)
  }
}

function turnAppearance(a: number, turns: number) {
  const rect = scratch(16)
  if (!rect) throw new Error('Out of memory')
  try {
    if (!mod.FPDFAnnot_GetRect(a, rect)) throw new Error("Couldn't read the note's box")
    const [l, t, rr, b] = [getF(rect), getF(rect + 4), getF(rect + 8), getF(rect + 12)]
    const setRect = (left: number, top: number, right: number, bottom: number) => {
      mod.pdfium.setValue(rect + 0, left, 'float')
      mod.pdfium.setValue(rect + 4, top, 'float')
      mod.pdfium.setValue(rect + 8, right, 'float')
      mod.pdfium.setValue(rect + 12, bottom, 'float')
      return !!mod.FPDFAnnot_SetRect(a, rect)
    }
    const setMatrix = (m: number[]) => {
      const mp = scratch(24)
      if (!mp) throw new Error('Out of memory')
      try {
        m.forEach((v, i) => mod.pdfium.setValue(mp + i * 4, v, 'float'))
        if (!mod.EPDFAnnot_SetAPMatrix(a, 0, mp)) throw new Error("Couldn't turn the note's text")
      } finally {
        free(mp)
      }
    }
    // embedpdf draws the note with its blend mode, such as /Multiply. Keep it.
    const blend = mod.EPDFAnnot_GetBlendMode(a)
    const generate = () => (blend > 0 ? mod.EPDFAnnot_GenerateAppearanceWithBlend(a, blend) : mod.EPDFAnnot_GenerateAppearance(a))
    let swapped = false
    try {
      // Everything here stays in page space, so the page's origin and boxes don't matter.
      // The turned rect shares the stored rect's lower left corner, and each /Matrix maps
      // it back onto the stored rect.
      if (turns !== 2) {
        swapped = true
        if (!setRect(l, b + (rr - l), l + (t - b), b)) throw new Error("Couldn't set the note's box")
      }
      if (!generate()) throw new Error("Couldn't draw the note")
      if (swapped) {
        if (!setRect(l, t, rr, b)) throw new Error("Couldn't set the note's box")
        swapped = false
      }
      setMatrix(turnMatrix(turns, l, t, rr, b))
    } catch (err) {
      // Put the stored rect back and draw the note along the page, as embedpdf did.
      if (swapped && !setRect(l, t, rr, b)) throw new RectLost("Couldn't put the note's box back")
      generate()
      throw err
    }
  } finally {
    free(rect)
  }
}

async function updateAnnotation(key: number, annot: PdfAnnotationObject) {
  const p = page(key)
  forgetPage(key)
  // embedpdf regenerates the appearance along the page; turn it back if Writan turned it.
  const turns = turnsWithPage(annot) ? writanTurns(p, annot.id) : 0
  await task(engine.updatePageAnnotation(doc!, p, clean(writtenRect(p, annot), p.index)))
  turnFreeText(p, annot.id, turns)
}

async function removeAnnotation(key: number, annot: PdfAnnotationObject) {
  const p = page(key)
  forgetPage(key)
  // Images can't be rebuilt from the annotation object, so keep their drawing for undo.
  let appearance: ArrayBuffer | null = null
  if (annot.type === PdfAnnotationSubtype.STAMP) {
    appearance = await internals
      .exportAnnotationAppearanceAsPdf(doc!, p, annot)
      .toPromise()
      .catch(() => null)
  }
  const turns = turnsWithPage(annot) ? writanTurns(p, annot.id) : 0
  await task(engine.removePageAnnotation(doc!, p, annot))
  const token = nextToken++
  removedAnnots.set(token, { page: key, annot, appearance, turns })
  return token
}

async function restoreAnnotation(token: number) {
  const saved = removedAnnots.get(token)
  if (!saved) throw new Error('Nothing to restore')
  // Hold the token while restoring and give it back if that fails, so undo can try again.
  removedAnnots.delete(token)
  forgetPage(saved.page)
  const p = page(saved.page)
  let id: string
  try {
    id = (await task(engine.createPageAnnotation(doc!, p, printable(clean(writtenRect(p, saved.annot), p.index)), (saved.appearance ? { appearance: saved.appearance } : undefined) as never))) as string
  } catch (err) {
    removedAnnots.set(token, saved)
    throw err
  }
  // Only while the page is turned as it was when the note was deleted.
  if (saved.turns === quarterTurns(p.rotation)) turnFreeText(p, id, saved.turns)
  return id
}

async function setField(key: number, annot: PdfAnnotationObject, value: { text: string } | { checked: boolean } | { option: number }) {
  forgetPage(key)
  const v = 'text' in value ? { kind: 'text' as const, text: value.text } : 'checked' in value ? { kind: 'checked' as const, checked: value.checked } : { kind: 'selection' as const, index: value.option, isSelected: true }
  await task(engine.setFormFieldValue(doc!, page(key), annot as PdfWidgetAnnoObject, v))
}

// ── Search and outline

async function search(key: number, query: string, matchCase: boolean): Promise<Box[][]> {
  const hits = await task(engine.searchInPage(doc!, page(key), query, matchCase ? 1 : 0))
  return hits.map((h) => h.rects.map(toBox))
}

/**
 * Each page's text as PDFium searches it, folded (see searchFold), by key. A search reads the
 * text of every page; each search after that (one per letter typed) only asks PDFium about the
 * pages whose text can hold the query. Kept until the page changes, up to SEARCH_TEXT_BYTES.
 */
const searchTexts = new Map<number, string>()
const SEARCH_TEXT_BYTES = 24 * 1024 * 1024
let searchTextBytes = 0

function forgetSearchText(key: number) {
  const text = searchTexts.get(key)
  if (text !== undefined) searchTextBytes -= text.length * 2
  searchTexts.delete(key)
}

/** The page's text, as FPDFText_FindStart searches it, folded. */
function searchText(key: number): string {
  const known = searchTexts.get(key)
  if (known !== undefined) return known
  const p = page(key)
  const pc = ctx().acquirePage(p.index)
  let text = ''
  try {
    const tp = pc.getTextPage()
    const count = mod.FPDFText_CountChars(tp)
    if (count > 0) {
      const buf = scratch(2 * (count + 1))
      try {
        // UTF-16 units written, with the closing zero. Read as units, so nothing is replaced or cut short.
        const units = Math.max(0, Math.min(count, mod.FPDFText_GetText(tp, 0, count, buf) - 1))
        const view = new Uint16Array(heap().HEAPU8.buffer, buf, units)
        const parts: string[] = []
        for (let i = 0; i < units; i += 8192) parts.push(String.fromCharCode(...view.subarray(i, i + 8192)))
        text = parts.join('')
      } finally {
        free(buf)
      }
    }
  } finally {
    pc.release()
  }
  const folded = searchFold(text)
  searchTexts.set(key, folded)
  searchTextBytes += folded.length * 2
  for (const oldest of searchTexts.keys()) {
    if (searchTextBytes <= SEARCH_TEXT_BYTES) break
    forgetSearchText(oldest)
  }
  return folded
}

/**
 * Matches on the first of `keys`, and on as many after it as fit in BATCH_BUDGET_MS. `searched`
 * is how many of `keys` that was; the caller asks again for the rest.
 */
async function searchBatch(keys: number[], query: string, matchCase: boolean): Promise<{ hits: { key: number; boxes: Box[][] }[]; searched: number }> {
  const started = performance.now()
  // PDFium's leading-whitespace search path can match across skipped words, which the
  // contiguous folded-text prefilter cannot rule out safely.
  const skipPrefilter = /^\s/.test(query)
  const folded = skipPrefilter ? '' : searchFold(query)
  const hits: { key: number; boxes: Box[][] }[] = []
  let searched = 0
  for (const key of keys) {
    if (searched && performance.now() - started > BATCH_BUDGET_MS) break
    searched++
    if (!skipPrefilter && folded && !searchText(key).includes(folded)) continue
    const boxes = await search(key, query, matchCase)
    if (boxes.length) hits.push({ key, boxes })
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
  searchTexts.clear()
  searchTextBytes = 0
  photos.clear()
  photoBytes = 0
}

async function outline(): Promise<OutlineItem[]> {
  const { bookmarks } = await task(engine.getBookmarks(doc!))
  const convert = (b: PdfBookmarkObject): OutlineItem => {
    const target = linkTarget(b.target)
    return { title: b.title, page: target?.page, y: target?.y, url: target?.url, children: (b.children ?? []).map(convert) }
  }
  return bookmarks.map(convert)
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

function duplicate(key: number) {
  const index = indexOf(key)
  const docPtr = ctx().docPtr
  if (!withIndices([index], (ptr) => mod.FPDF_ImportPagesByIndex(docPtr, docPtr, ptr, 1, index + 1))) throw new Error('Couldn’t duplicate the page')
  return readPages()
}

function insertBlank(at: number, width: number, height: number) {
  const ptr = mod.FPDFPage_New(ctx().docPtr, at, width, height)
  if (!ptr) throw new Error('Couldn’t add a page')
  mod.FPDF_ClosePage(ptr)
  return readPages()
}

function insertPdf(at: number, bytes: ArrayBuffer, password = '') {
  const src = new Uint8Array(bytes)
  const filePtr = scratch(src.length)
  heap().HEAPU8.set(src, filePtr)
  const srcDoc = mod.FPDF_LoadMemDocument(filePtr, src.length, password)
  try {
    if (!srcDoc) {
      throw new Error(mod.FPDF_GetLastError() === 4 ? 'That PDF is password protected, so its pages can’t be inserted.' : 'That file isn’t a PDF Writan can read.')
    }
    const count = mod.FPDF_GetPageCount(srcDoc)
    if (!mod.FPDF_ImportPagesByIndex(ctx().docPtr, srcDoc, 0, 0, at)) throw new Error('Couldn’t insert the pages')
    return { pages: readPages(), count }
  } finally {
    if (srcDoc) mod.FPDF_CloseDocument(srcDoc)
    free(filePtr)
  }
}

function deletePages(keys: number[]) {
  const c = ctx()
  const sorted = [...new Set(keys.map(indexOf))].sort((a, b) => a - b)
  if (sorted.length >= mod.FPDF_GetPageCount(c.docPtr)) throw new Error('A PDF needs at least one page.')
  // Keep a copy for undo.
  trashDoc ||= mod.FPDF_CreateNewDocument()
  const base = mod.FPDF_GetPageCount(trashDoc)
  withIndices(sorted, (ptr) => mod.FPDF_ImportPagesByIndex(trashDoc, c.docPtr, ptr, sorted.length, base))
  for (const i of [...sorted].reverse()) mod.FPDFPage_Delete(c.docPtr, i)
  const token = nextToken++
  deletedPages.set(token, { at: sorted, trashIndices: sorted.map((_, i) => base + i) })
  return { pages: readPages(), token }
}

function restorePages(token: number) {
  const saved = deletedPages.get(token)
  if (!saved) throw new Error('Nothing to restore')
  deletedPages.delete(token)
  const docPtr = ctx().docPtr
  // Ascending order, so each page lands where it was.
  saved.at.forEach((at, i) => withIndices([saved.trashIndices[i]], (ptr) => mod.FPDF_ImportPagesByIndex(docPtr, trashDoc, ptr, 1, at)))
  return readPages()
}

async function extract(keys: number[]) {
  return task(engine.extractPages(doc!, keys.map(indexOf)))
}

// ── Open and save

async function open(bytes: ArrayBuffer, password: string): Promise<OpenResult> {
  // A preview opens each new version in the same worker; the old one goes first.
  if (doc) {
    const old = doc
    doc = null
    await task(engine.closeDocument(old)).catch(() => {})
  }
  forgetPhotos()
  forgetPages()
  notPhotos.clear()
  plainStreams.clear()
  fileJpegs = null
  fileLength = bytes.byteLength
  const opened = await task(engine.openDocumentBuffer({ id: DOC_ID, content: bytes }, { password }))
  doc = opened
  openPassword = password
  setPages(opened.pages)
  hasForms = mod.FPDF_GetFormType(ctx().docPtr) !== 0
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
  return { pages, meta, encrypted: opened.isEncrypted, hasForm: hasForms }
}

const save = () => task(engine.saveAsCopy(doc!))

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
      // Form fields are flattened as they print; links and popups have nothing to draw.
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
 * Save, open the result as a second document, bake every page's annotations and form fields
 * into its content (what prints, plus marks shown on screen; hidden ones go), and save that.
 * The open document is untouched.
 */
async function flatten(): Promise<ArrayBuffer> {
  const bytes = await save()
  const copy = await task(engine.openDocumentBuffer({ id: FLAT_ID, content: bytes }, { password: openPassword }))
  try {
    const c = internals.cache.getContext(FLAT_ID)
    if (!c) throw new Error('Couldn’t make the copy')
    for (let i = 0; i < copy.pageCount; i++) {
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
    return await task(engine.saveAsCopy(copy))
  } finally {
    await task(engine.closeDocument(copy)).catch(() => {})
  }
}

// ── Message loop

const api: { [M in Method]: (...args: never[]) => unknown } = {
  open,
  render,
  renderGrayscale,
  text,
  pageTextStats,
  pageTextStatsBatch,
  documentTextStats,
  textBoxes,
  layout,
  annotations,
  createAnnotation,
  updateAnnotation,
  removeAnnotation,
  restoreAnnotation,
  setField,
  search,
  searchBatch,
  outline,
  rotate,
  move,
  duplicate,
  insertBlank,
  insertPdf,
  deletePages,
  restorePages,
  extract,
  save,
  flatten,
  memory: () => heap().HEAPU8.length,
} satisfies { [M in Method]: (...args: Parameters<Api[M]>) => ReturnType<Api[M]> | Promise<ReturnType<Api[M]>> }

/** Requests can arrive before the boot message (the module compiles meanwhile); they wait for it. */
let startBoot!: (msg: Boot) => void
const ready = new Promise<void>((resolve, reject) => {
  startBoot = (msg) => void boot(msg).then(resolve, reject)
})
ready.catch((err) => console.error('PDFium failed to start', err))
const queue: { id: number; method: Method; args: unknown[]; priority: number }[] = []
let running = false
/**
 * Recognizing text waits until no page has been asked to be drawn for this long. Drawing a page
 * for it can take a second, and once started it can't be stopped, so starting one between two
 * pages of a scroll would leave the next page blank until it's done.
 */
const OCR_WAITS_FOR_QUIET_MS = 600
/** But it doesn't wait longer than this, so reading on and on doesn't hold it back for good. */
const OCR_WAITS_AT_MOST_MS = 5000
let lastDrawing = -Infinity
/** When recognizing text first waited, since it last ran. */
let ocrWaitingSince: number | null = null
let quietTimer: ReturnType<typeof setTimeout> | undefined
// Yield between requests through a message channel (setTimeout would add 4 ms each time).
const tick = new MessageChannel()
tick.port1.onmessage = () => void runNext()

async function runNext() {
  if (running || !queue.length) return
  running = true
  await ready.catch(() => {})
  if (!queue.length) {
    // Everything waiting was cancelled meanwhile.
    running = false
    return
  }
  let best = 0
  for (let i = 1; i < queue.length; i++) if (queue[i].priority < queue[best].priority) best = i
  if (queue[best].priority >= Priority.ocr) {
    const now = performance.now()
    ocrWaitingSince ??= now
    const wait = Math.min(lastDrawing + OCR_WAITS_FOR_QUIET_MS, ocrWaitingSince + OCR_WAITS_AT_MOST_MS) - now
    if (wait > 0) {
      running = false
      clearTimeout(quietTimer)
      quietTimer = setTimeout(() => tick.port2.postMessage(0), wait)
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
    const result = await (api[req.method] as (...a: unknown[]) => unknown)(...req.args)
    response.result = result
    if (result instanceof ArrayBuffer) transfer.push(result)
    else if (result && typeof result === 'object' && 'bands' in result) {
      for (const band of (result as Bitmap).bands) transfer.push((band.image ?? band.data)!)
    } else if (result && typeof result === 'object' && 'data' in result && result.data instanceof ArrayBuffer) {
      transfer.push(result.data)
    } else if (result && typeof result === 'object' && 'pictures' in result) {
      for (const picture of (result as PageLayout).pictures) transfer.push(picture.data)
    }
  } catch (err) {
    const e = err as Error & { code?: number }
    response.error = { message: e.message || String(err), code: e.code }
  }
  self.postMessage(response, transfer)
  running = false
  if (queue.length) tick.port2.postMessage(0)
}

self.onmessage = (e: MessageEvent<Request | Boot>) => {
  const msg = e.data
  if ('boot' in msg) {
    startBoot(msg)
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
  if (msg.method === 'render' && msg.priority < Priority.thumbnails) lastDrawing = performance.now()
  tick.port2.postMessage(0)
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
