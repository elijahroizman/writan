// Shared state for one open PDF: the engine, the page list, and small caches the page view and
// the thumbnails both use. Pages are identified by `key` (their object number), so cached text
// and thumbnails follow a page when it moves.

import type { PdfEngine } from './client'
import { Cancelled, isCancelled, Priority } from './client'
import type { PageOcrText } from '../ocr'
import { fold } from '../ocr'
import { formFieldsOf, type Annot, type Bitmap, type Box, type FormFieldState, type Layers, type PageInfo } from './protocol'
import { buildPageText, type PageText } from '../text/model'
import { pdfDarkPage } from '../../../engine/pageColors'
import { yieldToMain } from '../../../lib/images/mediaClient'

export const THUMB_WIDTH = 150

/** Least-recently-used map with an optional size budget. */
class Lru<V> {
  private map = new Map<string, { value: V; size: number }>()
  private total = 0
  constructor(
    private maxEntries: number,
    private maxSize = Infinity,
    private onEvict?: (value: V, key: string) => void,
  ) {}
  /** The value without making it the most recently used. */
  peek(key: string) {
    return this.map.get(key)?.value
  }
  get(key: string) {
    const hit = this.map.get(key)
    if (!hit) return undefined
    this.map.delete(key)
    this.map.set(key, hit)
    return hit.value
  }
  set(key: string, value: V, size = 0) {
    this.delete(key)
    this.map.set(key, { value, size })
    this.total += size
    for (const [k] of this.map) {
      if (this.map.size <= this.maxEntries && this.total <= this.maxSize) break
      this.delete(k)
    }
  }
  delete(key: string) {
    const hit = this.map.get(key)
    if (!hit) return
    this.map.delete(key)
    this.total -= hit.size
    this.onEvict?.(hit.value, key)
  }
  clear() {
    for (const key of [...this.map.keys()]) this.delete(key)
  }
  keys() {
    return this.map.keys()
  }
  get size() {
    return this.map.size
  }
}

/** A form field's new answer: the field's name, and whether it's filled in now. */
type Answer = { group: string; filled: boolean }

/** Between the drawings of pages that changed together (touchAll). */
const REDRAW_GAP_MS = 50
/** How long nothing has to happen before those off screen are drawn, and the thumbnails. */
const REDRAW_QUIET_MS = 1000
/** How often to look whether one of those has come on screen meanwhile. */
const REDRAW_LOOK_MS = 250
/** With more fields than this changed on a page, all of it is drawn again. */
const MAX_CHANGED_BOXES = 8
/** Pages' form fields kept (see DocStore.formFields): about 120 bytes and the name for each field. */
const FORM_MAX_PAGES = 4000
const FORM_MAX_BYTES = 4 * 1024 * 1024
/** Pages per request for form fields; the worker answers for fewer when they take long. */
const FORM_BATCH = 256

function estimateFormBytes(fields: FormFieldState[]): number {
  let bytes = 64
  for (const f of fields) bytes += 120 + f.group.length * 2
  return bytes
}

const OCR_MAX_PAGES = 1000
const OCR_MAX_BYTES = 16 * 1024 * 1024

function estimateOcrBytes(page: PageOcrText): number {
  let bytes =
    128 +
    (page.text.length + page.foldedText.length) * 2 +
    page.word.byteLength +
    page.offset.byteLength +
    page.line.byteLength
  for (const w of page.words) bytes += 96 + w.text.length * 2
  return bytes
}

/**
 * A request several callers can wait for, which is cancelled when all of them have stopped
 * waiting (callers without a signal never stop).
 */
interface SharedJob {
  ctrl: AbortController
  /** Callers still waiting for it. */
  waiting: number
  settled: boolean
}

export interface Thumb {
  url: string
  rotation: number
  rev: number
  /** The dark page's colors it was drawn in (engine/pageColors.ts), or '' for the real ones. */
  colors: string
  /** Drawn in colors the sidebar isn't showing (a preview's real ones): not kept, so its URL is the caller's to free. */
  uncached?: true
}

export class DocStore {
  pages: PageInfo[] = []
  /** Bumped when a page's content changes (annotations), so its renders are redone. */
  private revs = new Map<number, number>()
  /** Bumped as well when only a page's annotations changed, and their drawing comes later (reread). */
  private rereads = new Map<number, number>()
  private lastHighlight?: { key: number; rev: number; box: Box }
  /** Where a page's newest drawing differs from the one before, by key, when that's only in some fields. */
  private changedIn = new Map<number, { rev: number; boxes: Box[] }>()
  /** Bumped when OCR text for a page is added or cleared. */
  private ocrRevs = new Map<number, number>()
  private revTickValue = 0
  private listeners = new Set<() => void>()
  private revListeners = new Set<() => void>()
  private keyListeners = new Map<number, Set<() => void>>()
  private thumbListeners = new Map<number, Set<() => void>>()
  /** Pages waiting to draw again (touchAll), by key, and whether their fields are already counted as they are now, and the field that's all that changed. */
  private toRedraw = new Map<number, { counted: boolean; group?: string }>()
  /** Pages drawn again whose thumbnails still wait, with the rev those are of. */
  private oldThumbs = new Map<number, number>()
  private redrawTimer: ReturnType<typeof setTimeout> | undefined
  private redrawAsked = 0
  /** Whether a page is on screen, from the viewer. */
  onScreen: ((key: number) => boolean) | null = null
  private thumbSubCount = 0
  /** Each page's text in reading order (text/model.ts), by `key:rotation`; `textNow` has the ones that came. */
  private text = new Lru<Promise<PageText>>(48, Infinity, (_, id) => this.textNow.delete(id))
  private textNow = new Map<string, PageText>()
  private annots = new Lru<Promise<Annot[]>>(48)
  /** Where each field shows on the pages whose annotations were read last, read-only ones too, by `key:rotation`. */
  private fieldBoxes = new Lru<{ name: string; box: Box }[]>(48)
  /** Each page's fillable form fields by key, with the page's rev they were read at. */
  private forms = new Lru<{ rev: number; fields: FormFieldState[] }>(FORM_MAX_PAGES, FORM_MAX_BYTES)
  /** Bumped when `forms` is cleared, so an answer asked for before then isn't kept. */
  private formsGen = 0
  /** Text and annotation requests still running, by cache and id. */
  private jobs = new Map<Lru<Promise<unknown>>, Map<string, SharedJob>>()
  /** Text recognized on scanned pages, by `key:rotation`, bounded by page count and byte budget. */
  private ocr = new Lru<PageOcrText>(OCR_MAX_PAGES, OCR_MAX_BYTES, (value, id) => {
    // Keep compact folded text (~1 KB/page) for Find on evicted pages while dropping heavy run/box arrays.
    this.ocrFolded.set(id, value.foldedText, value.foldedText.length * 2 + 64)
    this.text.delete(id)
    const sep = id.indexOf(':')
    const key = Number(sep === -1 ? id : id.slice(0, sep))
    if (Number.isFinite(key)) {
      this.ocrRevs.set(key, this.ocrRev(key) + 1)
      this.emitKey(key)
    }
  })
  /** Compact folded text index for evicted OCR pages so Find can re-hydrate only matching pages. */
  private ocrFolded = new Lru<string>(4000, 4 * 1024 * 1024)
  /** All `key:rotation` entries recognized since the last clear, even if evicted from `ocr`. */
  private ocrRecognized = new Set<string>()
  /** Thumbnails as small JPEGs, newest version per page. Cheap enough to keep many. */
  private thumbs = new Lru<Thumb>(4000, 48 * 1024 * 1024, (t) => URL.revokeObjectURL(t.url))
  private thumbJobs = new Map<string, Promise<Thumb | null>>()
  private thumbAborters = new Map<string, AbortController>()
  private destroyed = false

  constructor(readonly engine: PdfEngine) {}

  subscribe(fn: () => void) {
    this.listeners.add(fn)
    return () => void this.listeners.delete(fn)
  }
  private emit() {
    for (const fn of this.listeners) fn()
  }

  subscribeRev(fn: () => void) {
    this.revListeners.add(fn)
    return () => void this.revListeners.delete(fn)
  }
  revTick = () => this.revTickValue
  private emitRev() {
    this.revTickValue++
    for (const fn of this.revListeners) fn()
  }

  subscribeKey(key: number, fn: () => void) {
    let set = this.keyListeners.get(key)
    if (!set) {
      set = new Set()
      this.keyListeners.set(key, set)
    }
    set.add(fn)
    return () => {
      set.delete(fn)
      if (!set.size) this.keyListeners.delete(key)
    }
  }
  private emitKey(key: number) {
    const set = this.keyListeners.get(key)
    if (set) for (const fn of set) fn()
  }

  /**
   * Hear when a page's thumbnail changes. With `wants` false the listener only hears of
   * thumbnails something else asked for: it doesn't make page drawings produce them.
   */
  subscribeThumb(key: number, fn: () => void, wants = true) {
    let set = this.thumbListeners.get(key)
    if (!set) {
      set = new Set()
      this.thumbListeners.set(key, set)
    }
    set.add(fn)
    if (wants) this.thumbSubCount++
    return () => {
      if (set.delete(fn) && wants) this.thumbSubCount--
      if (!set.size) this.thumbListeners.delete(key)
    }
  }
  hasThumbSubscribers() {
    return this.thumbSubCount > 0
  }
  private emitThumb(key: number) {
    const set = this.thumbListeners.get(key)
    if (set) for (const fn of set) fn()
  }

  setPages(pages: PageInfo[]) {
    this.pages = pages
    this.lastHighlight = undefined
    this.emit()
    this.emitRev()
  }

  /** After the engine reopened the file: keys may now name other pages, so forget what we cached. */
  reopened(pages: PageInfo[]) {
    const same = pages.length === this.pages.length && pages.every((p, i) => p.key === this.pages[i].key && p.rotation === this.pages[i].rotation)
    if (!same) {
      this.text.clear()
      this.ocr.clear()
      this.ocrFolded.clear()
      this.ocrRecognized.clear()
      this.fieldBoxes.clear()
      this.clearForms()
      this.thumbs.clear()
      this.revs.clear()
      this.rereads.clear()
      this.oldThumbs.clear()
      this.changedIn.clear()
      this.ocrRevs.clear()
    }
    // Those on screen are read again: one that a save changed can have another name now (nameMarks).
    this.annots.clear()
    for (const key of this.keyListeners.keys()) this.rereads.set(key, (this.rereads.get(key) ?? 0) + 1)
    this.setPages(pages)
    for (const key of this.keyListeners.keys()) this.emitKey(key)
    for (const key of this.thumbListeners.keys()) this.emitThumb(key)
  }

  /** A different document now (a recompiled preview): drop every cache and redraw every page. */
  replaced(pages: PageInfo[]) {
    this.text.clear()
    this.ocr.clear()
    this.ocrFolded.clear()
    this.ocrRecognized.clear()
    this.annots.clear()
    this.fieldBoxes.clear()
    this.clearForms()
    this.thumbs.clear()
    this.ocrRevs.clear()
    // Revs only go up, so pages that keep their key still redraw.
    for (const page of pages) this.revs.set(page.key, this.rev(page.key) + 1)
    this.setPages(pages)
    for (const key of this.keyListeners.keys()) this.emitKey(key)
    for (const key of this.thumbListeners.keys()) this.emitThumb(key)
  }

  rev(key: number) {
    return this.revs.get(key) ?? 0
  }
  /** The rev a page's thumbnail should be of: the page's, but for a moment after it changed with others (touchAll). */
  thumbRev(key: number) {
    return this.oldThumbs.get(key) ?? this.rev(key)
  }
  /** Changes when a page's annotations have to be read again: with each drawing, and in between (reread). */
  annotRev(key: number) {
    return this.rev(key) + (this.rereads.get(key) ?? 0)
  }
  ocrRev(key: number) {
    return this.ocrRevs.get(key) ?? 0
  }

  addedHighlight(key: number, rev: number) {
    const last = this.lastHighlight
    return last?.key === key && last.rev === rev ? last.box : undefined
  }

  /** Layers shown or hidden unlike the file shows them when it opens, for every drawing (see Api.render), or null. */
  layers: Layers | null = null

  /** Show and hide layers in every drawing from now on, and draw every page again. */
  setLayers(layers: Layers) {
    this.layers = Object.keys(layers).length ? layers : null
    this.lastHighlight = undefined
    for (const page of this.pages) {
      this.revs.set(page.key, this.rev(page.key) + 1)
      this.oldThumbs.delete(page.key)
      this.emitKey(page.key)
      this.emitThumb(page.key)
    }
    this.emitRev()
  }

  /** The only parts of a page that `rev` changed, if that's known. */
  changedBoxes(key: number, rev: number) {
    const last = this.changedIn.get(key)
    return last?.rev === rev ? last.boxes : undefined
  }

  /** Before a page's rev goes up: notes where the field `group` shows on it, if a new answer to that is all that changed. */
  private noteChange(page: PageInfo, group?: string) {
    this.changedIn.delete(page.key)
    // On a turned page, PDFium's box for a field isn't turned.
    const fields = group && !page.rotation ? this.fieldBoxes.get(`${page.key}:${page.rotation}`) : undefined
    const boxes = fields?.flatMap((f) => (f.name === group ? [f.box] : [])) ?? []
    if (boxes.length && boxes.length <= MAX_CHANGED_BOXES) this.changedIn.set(page.key, { rev: this.rev(page.key) + 1, boxes })
  }

  /** A page's drawing changed (annotation added, moved, removed, form filled). With `group`, only that field did. */
  touch(index: number, highlight?: Box, group?: string) {
    const page = this.pages[index]
    if (!page) return
    this.noteChange(page, group)
    const rev = this.rev(page.key) + 1
    this.revs.set(page.key, rev)
    this.oldThumbs.delete(page.key)
    this.lastHighlight = highlight ? { key: page.key, rev, box: highlight } : undefined
    this.emitKey(page.key)
    this.emitThumb(page.key)
    this.emitRev()
  }

  /** The annotations on these pages changed, but their drawing isn't ready: read them again, and leave the pages as they look. */
  reread(keys: number[]) {
    for (const key of keys) {
      this.rereads.set(key, (this.rereads.get(key) ?? 0) + 1)
      this.emitKey(key)
    }
    this.emitRev()
  }

  /**
   * The drawings of several pages changed at once, by key: a form can have a field on every page.
   * With `answer`, that's all that changed on them, so their fields needn't be read again to count them.
   */
  touchAll(keys: number[], answer?: Answer) {
    const changed = new Set(keys)
    for (const { key } of this.pages) {
      if (!changed.has(key)) continue
      const kept = answer && this.forms.get(String(key))
      const counted = !!kept && kept.rev === this.annotRev(key)
      if (counted) this.keepForm(key, kept.fields.map((f) => (f.group === answer.group ? { ...f, filled: answer.filled } : f)))
      // Those in view are drawn one at a time: all at once, they'd hold up what the person does next.
      if (this.keyListeners.has(key) || this.thumbListeners.has(key)) {
        const before = this.toRedraw.get(key)
        this.toRedraw.set(key, { counted: counted && before?.counted !== false, group: !before || before.group === answer?.group ? answer?.group : undefined })
      } else this.redrawn(key, counted)
    }
    this.redrawAsked = performance.now()
    this.redrawLater(REDRAW_GAP_MS)
  }

  private keepForm(key: number, fields: FormFieldState[]) {
    this.forms.set(String(key), { rev: this.annotRev(key), fields }, estimateFormBytes(fields))
  }

  /** A page's next drawing is a new one. With `counted`, what's kept of its fields still holds. */
  private redrawn(key: number, counted: boolean) {
    const kept = counted ? this.forms.get(String(key)) : undefined
    const holds = kept?.rev === this.annotRev(key)
    this.revs.set(key, this.rev(key) + 1)
    if (kept && holds) this.keepForm(key, kept.fields)
  }

  private redrawLater(ms: number) {
    clearTimeout(this.redrawTimer)
    this.redrawTimer = setTimeout(() => this.redrawNext(), ms)
  }

  /**
   * Draws the next page of `toRedraw`, but never while an edit or a save is on its way. Pages on
   * screen come right away. The others and the thumbnails wait until the person has paused.
   */
  private redrawNext() {
    if (this.destroyed) return
    if (this.engine.acting) return this.redrawLater(REDRAW_GAP_MS)
    const waiting = [...this.toRedraw.keys()]
    const pause = Math.max(this.redrawAsked, this.engine.lastAction) + REDRAW_QUIET_MS - performance.now()
    const key = waiting.find((k) => this.onScreen?.(k)) ?? (pause > 0 ? undefined : waiting[0])
    if (key !== undefined) {
      if (!this.oldThumbs.has(key)) this.oldThumbs.set(key, this.rev(key))
      const { counted, group } = this.toRedraw.get(key)!
      const page = this.pages.find((p) => p.key === key)
      if (page) this.noteChange(page, group)
      this.redrawn(key, counted)
      this.toRedraw.delete(key)
      this.emitKey(key)
    } else if (pause > 0) return this.redrawLater(Math.min(pause, REDRAW_LOOK_MS))
    else {
      const [thumb] = this.oldThumbs.keys()
      if (thumb === undefined) return this.emitRev()
      this.oldThumbs.delete(thumb)
      this.emitKey(thumb)
      this.emitThumb(thumb)
    }
    this.redrawLater(REDRAW_GAP_MS)
  }

  /** Text recognized on a scanned page, as it's now turned. */
  ocrText(page: PageInfo): PageOcrText | undefined {
    return this.ocr.get(`${page.key}:${page.rotation}`)
  }

  /** Whether this page has already been recognized with the current language set (even if evicted). */
  hasOcrRecognized(page: PageInfo): boolean {
    return this.ocrRecognized.has(`${page.key}:${page.rotation}`)
  }

  /** Whether an evicted OCR page may match `query` and should be re-recognized to recover hit boxes. */
  ocrEvictedMatches(page: PageInfo, query: string): boolean {
    const id = `${page.key}:${page.rotation}`
    if (!this.ocrRecognized.has(id) || this.ocr.peek(id)) return false
    const needle = fold(query).trim().replace(/\s+/g, ' ')
    if (!needle) return false
    const folded = this.ocrFolded.get(id)
    // If even the compact folded index was evicted (>4000 pages), conservatively allow re-hydration.
    return folded === undefined ? true : folded.includes(needle)
  }

  /** Forget recognized text (the languages to read changed). */
  clearOcr() {
    if (!this.ocr.size && !this.ocrRecognized.size) return
    const affected = new Set<number>()
    for (const id of new Set([...this.ocr.keys(), ...this.ocrRecognized])) {
      this.text.delete(id)
      const sep = id.indexOf(':')
      const key = Number(sep === -1 ? id : id.slice(0, sep))
      if (Number.isFinite(key)) affected.add(key)
    }
    this.ocrRecognized.clear()
    this.ocr.clear()
    this.ocrFolded.clear()
    for (const key of affected) {
      this.ocrRevs.set(key, this.ocrRev(key) + 1)
      this.emitKey(key)
    }
  }

  setOcr(page: PageInfo, text: PageOcrText) {
    const id = `${page.key}:${page.rotation}`
    this.ocrRecognized.add(id)
    this.ocrFolded.delete(id)
    this.ocr.set(id, text, estimateOcrBytes(text))
    this.text.delete(id)
    this.ocrRevs.set(page.key, this.ocrRev(page.key) + 1)
    this.emitKey(page.key)
  }

  /**
   * The cached answer for `id`, or a new request for it. With `signal`, the caller can stop
   * waiting: a page that scrolled away. A request every caller stopped waiting for is cancelled
   * in the worker's queue, and its rejected promise is forgotten at once, so asking again starts
   * a new one.
   */
  private shared<T>(cache: Lru<Promise<T>>, id: string, signal: AbortSignal | undefined, request: (signal: AbortSignal) => Promise<T>): Promise<T> {
    if (signal?.aborted) return Promise.reject(new Cancelled())
    let jobs = this.jobs.get(cache as Lru<Promise<unknown>>)
    if (!jobs) this.jobs.set(cache as Lru<Promise<unknown>>, (jobs = new Map()))
    let hit = cache.get(id)
    let job = jobs.get(id)
    if (!hit) {
      const ctrl = new AbortController()
      const made = request(ctrl.signal)
      const created: SharedJob = { ctrl, waiting: 0, settled: false }
      job = created
      jobs.set(id, created)
      const done = () => {
        created.settled = true
        if (jobs.get(id) === created) jobs.delete(id)
      }
      const forget = () => {
        done()
        if (cache.peek(id) === made) cache.delete(id)
      }
      made.then(done, forget)
      ctrl.signal.addEventListener('abort', forget, { once: true })
      cache.set(id, made)
      hit = made
    }
    if (job && !job.settled) {
      const running = job
      if (!signal) running.waiting = Infinity
      else {
        running.waiting++
        signal.addEventListener('abort', () => !running.settled && --running.waiting <= 0 && running.ctrl.abort(), { once: true })
      }
    }
    return hit
  }

  /** The page's own text and any recognized on it (scanned pages have little or none of their own), in reading order. */
  getText(index: number, signal?: AbortSignal): Promise<PageText> {
    const page = this.pages[index]
    const id = `${page.key}:${page.rotation}`
    const made = this.shared(this.text, id, signal, (cancel) => {
      const ocr = this.ocr.get(id)
      return this.engine.call('glyphs', [page.key], { priority: Priority.text, signal: cancel }).then((glyphs) => {
        const text = buildPageText(glyphs, ocr?.words ?? [], page.width, page.height)
        if (this.text.peek(id) === made) this.textNow.set(id, text)
        return text
      })
    })
    return made
  }

  /** The page's text if it has come already. */
  textOf(index: number): PageText | undefined {
    const page = this.pages[index]
    return page && this.textNow.get(`${page.key}:${page.rotation}`)
  }

  /** The page's annotations, asked for at `priority` unless another caller already asked. */
  getAnnotations(index: number, signal?: AbortSignal, priority: number = Priority.text): Promise<Annot[]> {
    const page = this.pages[index]
    const id = `${page.key}:${page.rotation}:${this.annotRev(page.key)}`
    return this.shared(this.annots, id, signal, async (cancel) => {
      const list = await this.engine.call('annotations', [page.key], { priority, signal: cancel })
      this.fieldBoxes.set(`${page.key}:${page.rotation}`, list.flatMap((a) => (a.field?.name ? [{ name: a.field.name, box: a.box }] : [])))
      return list
    })
  }

  /**
   * The fillable form fields on the pages at `indices`, in that order. A page that changed since
   * it was last read is read again: from its annotations when the page view is already reading
   * them (a page just edited), otherwise in the worker, in short batches behind the drawing of
   * the pages in view. The rest come from what's kept. Rejects when `signal` aborts.
   */
  async formFields(indices: number[], signal?: AbortSignal): Promise<FormFieldState[][]> {
    const pages = indices.map((i) => this.pages[i])
    const out: FormFieldState[][] = pages.map(() => [])
    const gen = this.formsGen
    const keep = (i: number, rev: number, fields: FormFieldState[]) => {
      out[i] = fields
      const key = pages[i].key
      if (gen === this.formsGen && !this.destroyed) this.forms.set(String(key), { rev, fields }, estimateFormBytes(fields))
    }
    let todo: number[] = []
    const reading: Promise<void>[] = []
    pages.forEach((page, i) => {
      if (!page) return
      const rev = this.annotRev(page.key)
      const kept = this.forms.get(String(page.key))
      if (kept && kept.rev === rev) {
        out[i] = kept.fields
        return
      }
      const annots = this.annots.peek(`${page.key}:${page.rotation}:${rev}`)
      if (!annots) return void todo.push(i)
      reading.push(annots.then((list) => keep(i, rev, formFieldsOf(list)), () => void todo.push(i)))
    })
    await Promise.all(reading)
    if (signal?.aborted) throw new Cancelled()
    todo.sort((a, b) => a - b)
    while (todo.length) {
      const batch = todo.slice(0, FORM_BATCH)
      const revs = batch.map((i) => this.annotRev(pages[i].key))
      const got = await this.engine.call('formFields', [batch.map((i) => pages[i].key)], { priority: Priority.text, signal })
      if (!got.length) throw new Error('No form fields came back')
      got.forEach((fields, j) => keep(batch[j], revs[j], fields))
      todo = todo.slice(got.length)
    }
    return out
  }

  private clearForms() {
    this.forms.clear()
    this.formsGen++
  }

  /** The freshest thumbnail we have for a page, even if it's from before a rotation. */
  thumb(index: number): Thumb | undefined {
    const page = this.pages[index]
    return page && this.thumbs.get(String(page.key))
  }

  /**
   * Make an up-to-date thumbnail (low priority; cancelled with `signal`): on a dark page when
   * there is one, unless it's `real`, for the file's preview.
   */
  loadThumb(index: number, signal: AbortSignal, priority: number = Priority.thumbnails, real = false): Promise<Thumb | null> {
    const page = this.pages[index]
    const rev = this.rev(page.key)
    const dark = real ? null : pdfDarkPage()
    const colors = dark?.key ?? ''
    const have = this.thumbs.get(String(page.key))
    if (have && have.rotation === page.rotation && have.rev === rev && have.colors === colors) return Promise.resolve(have)
    // A file preview's real one is its own job: the sidebar's would drop it when the colors change.
    const job = `${page.key}:${page.rotation}:${rev}:${colors}${real ? ':real' : ''}`
    let pending = this.thumbJobs.get(job)
    if (!pending) {
      const ctrl = new AbortController()
      this.thumbAborters.set(job, ctrl)
      const onCallerAbort = () => ctrl.abort()
      signal.addEventListener('abort', onCallerAbort, { once: true })
      const scale = (THUMB_WIDTH * devicePixelRatioCapped()) / page.width
      pending = this.engine
        .call('render', [page.key, scale, null, dark && { page: dark.page, ink: dark.ink }, null, this.layers], { priority, signal: ctrl.signal })
        .then((bitmap) => this.storeThumb(page.key, page.rotation, rev, colors, bitmap, Math.round(page.width * scale), real))
        .catch((err) => {
          if (!isCancelled(err)) console.warn(err)
          return null
        })
        .finally(() => {
          signal.removeEventListener('abort', onCallerAbort)
          forget()
        })
      const forget = () => {
        if (this.thumbJobs.get(job) === pending) {
          this.thumbJobs.delete(job)
          this.thumbAborters.delete(job)
        }
      }
      ctrl.signal.addEventListener('abort', forget, { once: true })
      this.thumbJobs.set(job, pending)
    }
    return pending
  }

  /** Reuse a full-size page render for the thumbnail, so scanned pages aren't decoded twice. */
  async offerThumb(index: number, source: HTMLCanvasElement, colors: string) {
    const page = this.pages[index]
    if (!this.hasThumbSubscribers() || (page && this.oldThumbs.has(page.key))) return
    // Drawn in colors that have changed since.
    if (!page || colors !== (pdfDarkPage()?.key ?? '')) return
    const rev = this.rev(page.key)
    const have = this.thumbs.get(String(page.key))
    if (have && have.rotation === page.rotation && have.rev === rev && have.colors === colors) return
    const job = `${page.key}:${page.rotation}:${rev}:${colors}`
    this.thumbAborters.get(job)?.abort()
    const canvas = shrunk(source, Math.round(THUMB_WIDTH * devicePixelRatioCapped()))
    // Shrinking a page and encoding it each take a while, so breathe in between.
    await yieldToMain()
    const blob = await this.encode(canvas)
    if (blob) this.putThumb(page.key, page.rotation, rev, colors, blob)
  }

  private async storeThumb(key: number, rotation: number, rev: number, colors: string, bitmap: Bitmap, width: number, real: boolean): Promise<Thumb | null> {
    let canvas = document.createElement('canvas')
    canvas.width = bitmap.width
    canvas.height = bitmap.height
    drawBitmap(canvas, bitmap)
    // A page with a picture that can't be decoded this small comes bigger.
    if (width > 0 && bitmap.width > width) {
      const full = canvas
      canvas = shrunk(full, width)
      full.width = full.height = 0
    }
    const blob = await this.encode(canvas)
    return blob ? this.putThumb(key, rotation, rev, colors, blob, real) : null
  }

  private encode(canvas: HTMLCanvasElement) {
    return new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, 'image/jpeg', 0.85)).finally(() => {
      canvas.width = canvas.height = 0
    })
  }

  /**
   * Keeps a thumbnail drawn in the colors pages show now. One in other colors is dropped, unless
   * it's the `real` one a file preview asked for, which gets it to free.
   */
  private putThumb(key: number, rotation: number, rev: number, colors: string, blob: Blob, real = false): Thumb | null {
    if (this.destroyed) return null
    const have = this.thumbs.get(String(key))
    if (have && have.rev > rev && have.colors === colors) return have
    if (colors !== (pdfDarkPage()?.key ?? '')) return real ? { url: URL.createObjectURL(blob), rotation, rev, colors, uncached: true } : null
    const thumb: Thumb = { url: URL.createObjectURL(blob), rotation, rev, colors }
    this.thumbs.set(String(key), thumb, blob.size)
    this.emitThumb(key)
    return thumb
  }

  destroy() {
    this.destroyed = true
    for (const ctrl of this.thumbAborters.values()) ctrl.abort()
    this.thumbAborters.clear()
    this.thumbJobs.clear()
    this.thumbs.clear()
    this.text.clear()
    this.ocr.clear()
    this.ocrFolded.clear()
    this.ocrRecognized.clear()
    this.annots.clear()
    this.fieldBoxes.clear()
    this.clearForms()
    this.listeners.clear()
    this.revListeners.clear()
    this.keyListeners.clear()
    this.thumbListeners.clear()
    this.engine.destroy()
  }
}

/** Retina is plenty for page images; higher ratios just cost memory. */
export function devicePixelRatioCapped() {
  return Math.min(2, window.devicePixelRatio || 1)
}

/** A smaller copy of a drawing, `width` pixels wide. */
function shrunk(source: HTMLCanvasElement, width: number): HTMLCanvasElement {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = Math.max(1, Math.round((width * source.height) / source.width))
  const ctx = canvas.getContext('2d')!
  ctx.imageSmoothingQuality = 'high'
  ctx.drawImage(source, 0, 0, canvas.width, canvas.height)
  return canvas
}

/** Paint a worker bitmap into a canvas of the same size. */
export function drawBitmap(canvas: HTMLCanvasElement, bitmap: Bitmap, x = 0, y = 0) {
  const ctx = canvas.getContext('2d')!
  for (const band of bitmap.bands) {
    if (band.image) {
      ctx.drawImage(band.image, x, y + band.y)
      band.image.close()
    } else if (band.data) {
      ctx.putImageData(new ImageData(new Uint8ClampedArray(band.data), bitmap.width, band.height), x, y + band.y)
    }
  }
}
