// Compact, forward-only write-ahead log (WAL) for PDF crash recovery.
// Records lightweight JSON deltas for annotations, form edits, and page operations so background
// crash recovery appends a few hundred bytes to IndexedDB instead of running FPDF_SaveAsCopy on
// the PDFium worker. Structural or oversized operations invalidate the journal so recovery.ts
// falls back to a full snapshot only when necessary.

import type { PdfAnnotationObject, PdfWidgetAnnoObject } from '@embedpdf/models'
import { GIVEN_NAME, Priority, type Annot, type Api, type Box, type NewReply, type NoteText, type PageInfo, type RemovedMarks } from './engine/protocol'

export const PDF_WAL_VERSION = 1
/** Inline stamp/signature image cap (raw bytes). Larger images trigger a full snapshot fallback. */
export const PDF_WAL_MAX_IMAGE_BYTES = 256 * 1024

export interface AnnotLocator {
  id: string
  type: number
  rect: Box
  fieldName?: string
  exportValue?: string
  contents?: string
}

export type PdfFieldValue = { text: string } | { checked: boolean } | { option: number; selected?: boolean }

export type PdfWalOp =
  | { t: 'createAnnot'; page: number; annot: PdfAnnotationObject; imageB64?: string }
  | { t: 'updateAnnot'; page: number; target: AnnotLocator; annot: PdfAnnotationObject }
  | { t: 'removeAnnot'; page: number; target: AnnotLocator }
  | { t: 'setNote'; page: number; target: AnnotLocator; text: NoteText }
  | { t: 'addReply'; page: number; target: AnnotLocator; reply: NewReply }
  /** `removal` names it for a later 'restoreMarks'. */
  | { t: 'removeMarks'; page: number; targets: AnnotLocator[]; removal: number }
  | { t: 'restoreMarks'; page: number; removal: number }
  | { t: 'setField'; page: number; target: AnnotLocator; value: PdfFieldValue }
  | { t: 'rotate'; pages: number[]; turns: number }
  | { t: 'movePage'; from: number; to: number }
  /** `names`: what the copy's form fields are called, by the ones they're copied from. */
  | { t: 'duplicatePage'; page: number; names?: Record<string, string> }
  | { t: 'insertBlank'; at: number; width: number; height: number }
  | { t: 'deletePages'; indices: number[] }

export interface PdfWalDelta {
  v: typeof PDF_WAL_VERSION
  ops: PdfWalOp[]
}

/** Narrow engine interface used by WAL replay (satisfied by PdfEngine and unit-test fakes). */
export interface PdfWalEngine {
  call<M extends keyof Api>(method: M, args: Parameters<Api[M]>, opts?: { priority?: number }): Promise<Awaited<ReturnType<Api[M]>>>
}

/** Encode binary image bytes to base64 if within `PDF_WAL_MAX_IMAGE_BYTES`, or return `null` if too large. */
export function encodeWalImage(buffer: ArrayBuffer | Uint8Array | null | undefined): string | undefined | null {
  if (!buffer) return undefined
  const bytes = buffer instanceof Uint8Array ? buffer : new Uint8Array(buffer)
  if (bytes.byteLength === 0) return undefined
  if (bytes.byteLength > PDF_WAL_MAX_IMAGE_BYTES) return null
  const chunks: string[] = []
  const step = 0x8000
  for (let i = 0; i < bytes.length; i += step) {
    chunks.push(String.fromCharCode(...bytes.subarray(i, Math.min(bytes.length, i + step))))
  }
  return btoa(chunks.join(''))
}

/** Decode a base64 image string back into a fresh ArrayBuffer for PDFium transfer. */
export function decodeWalImage(b64: string): ArrayBuffer {
  const bin = atob(b64)
  const out = new Uint8Array(bin.length)
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
  return out.buffer
}

/** Build a compact, cross-session locator from a live annotation or raw PdfAnnotationObject. */
export function locatorForAnnot(annot: Annot | PdfAnnotationObject): AnnotLocator {
  const raw: PdfAnnotationObject = 'raw' in annot ? annot.raw : annot
  const box: Box =
    'box' in annot
      ? annot.box
      : {
          x: raw.rect.origin.x,
          y: raw.rect.origin.y,
          w: raw.rect.size.width,
          h: raw.rect.size.height,
        }
  const loc: AnnotLocator = {
    id: raw.id,
    type: raw.type,
    rect: { x: box.x, y: box.y, w: box.w, h: box.h },
  }
  if ('field' in annot && annot.field?.name) loc.fieldName = annot.field.name
  else {
    const widget = raw as Partial<PdfWidgetAnnoObject>
    if (widget.field?.name) loc.fieldName = widget.field.name
  }
  const exportValue = (raw as { exportValue?: unknown }).exportValue
  if (typeof exportValue === 'string' && exportValue) loc.exportValue = exportValue
  const contents = (raw as { contents?: unknown }).contents
  if (typeof contents === 'string' && contents) loc.contents = contents
  return loc
}

/**
 * Per-tab pending WAL journal. Records concrete forward-only ops until drained by
 * `takeDelta()`. If an unreplayable op occurs, `invalidate()` latches until `reset()`,
 * causing `takeDelta()` to return `null` so recovery.ts falls back to a full snapshot.
 */
export class PdfRecoveryJournal {
  private pending: PdfWalOp[] = []
  private invalidated = false
  // Page keys survive moves. Eviction only makes a later undo use a snapshot.
  private created = new Map<string, number>()

  rememberCreated(key: number, id: string): void {
    this.created.set(id, key)
    if (this.created.size > 4096) this.created.delete(this.created.keys().next().value!)
  }

  createdHere(key: number, id: string): boolean {
    return this.created.get(id) === key
  }

  /** Marks whose removal is in the journal since the last snapshot, which has them no more: only those can be put back by it. */
  private removals = new Set<number>()

  /** Whether the journal can put back what `removal` took away. */
  canRestore(removal: number): boolean {
    return this.removals.has(removal)
  }

  /** Bounded cache of small created stamp images (annotId -> base64) so undo-of-delete stays replayable. */
  private stampImages = new Map<string, string>()
  private stampBytes = 0
  private static readonly MAX_STAMP_ENTRIES = 64
  private static readonly MAX_STAMP_BYTES = 4 * 1024 * 1024

  record(op: PdfWalOp): void {
    if (this.invalidated) return
    this.pending.push(op)
    if (op.t === 'removeMarks') this.removals.add(op.removal)
  }

  invalidate(): void {
    this.pending = []
    this.removals.clear()
    this.invalidated = true
  }

  reset(): void {
    this.pending = []
    this.removals.clear()
    this.invalidated = false
  }

  clearCache(): void {
    this.created.clear()
    this.stampImages.clear()
    this.stampBytes = 0
  }

  rememberStampImage(id: string, b64: string): void {
    if (!id || !b64) return
    const prev = this.stampImages.get(id)
    if (prev !== undefined) {
      this.stampBytes -= prev.length
      this.stampImages.delete(id)
    }
    this.stampImages.set(id, b64)
    this.stampBytes += b64.length
    for (const oldest of this.stampImages.keys()) {
      if (this.stampImages.size <= PdfRecoveryJournal.MAX_STAMP_ENTRIES && this.stampBytes <= PdfRecoveryJournal.MAX_STAMP_BYTES) break
      const val = this.stampImages.get(oldest)!
      this.stampBytes -= val.length
      this.stampImages.delete(oldest)
    }
  }

  getStampImage(id: string): string | undefined {
    return this.stampImages.get(id)
  }

  /**
   * Drain pending ops as a compact JSON delta string.
   * Returns `''` when unchanged, a JSON string when ops are pending, or `null` when invalidated.
   */
  takeDelta(): string | null {
    if (this.invalidated) return null
    if (this.pending.length === 0) return ''
    const payload: PdfWalDelta = { v: PDF_WAL_VERSION, ops: this.pending }
    this.pending = []
    return JSON.stringify(payload)
  }
}

const RECT_EPS = 0.5

/** Without a stable /NM, even a small rounding change can swap two nearby candidates. */
export function uniqueAnnotMatch(list: Annot[], target: AnnotLocator): Annot | null {
  let match: Annot | null = null
  for (const a of list) {
    if (a.type !== target.type) continue
    if (target.fieldName !== undefined && a.field?.name !== target.fieldName) continue
    if (target.exportValue !== undefined && (a.raw as { exportValue?: unknown }).exportValue !== target.exportValue) continue
    if (target.contents !== undefined && a.raw.contents !== target.contents) continue
    if (Math.abs(a.box.x - target.rect.x) > RECT_EPS || Math.abs(a.box.y - target.rect.y) > RECT_EPS ||
        Math.abs(a.box.w - target.rect.w) > RECT_EPS || Math.abs(a.box.h - target.rect.h) > RECT_EPS) continue
    if (match) return null
    match = a
  }
  return match
}

export function resolveAnnotLocator(list: Annot[], target: AnnotLocator, idMap: Map<string, string>): Annot | null {
  const mappedId = idMap.get(target.id)
  // A made-up name can be another field's on a page that was copied again: only what it says about itself counts.
  const byId = mappedId === undefined && target.id.startsWith(GIVEN_NAME) ? [] : list.filter((a) => a.id === (mappedId ?? target.id))
  if (byId.length || mappedId !== undefined) return byId.length === 1 ? byId[0] : null
  const match = uniqueAnnotMatch(list, target)
  if (match) idMap.set(target.id, match.id)
  return match
}

export interface ReplayResult {
  pages: PageInfo[]
  applied: number
  failed: boolean
}

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const isIndex = (v: unknown) => Number.isSafeInteger(v) && Number(v) >= 0
const indices = (v: unknown) => Array.isArray(v) && v.length > 0 && v.every(isIndex) && new Set(v).size === v.length
const positive = (v: unknown) => Number.isFinite(v) && Number(v) > 0

function validTarget(v: unknown) {
  return isRecord(v) && typeof v.id === 'string' && v.id.length > 0 && isIndex(v.type) &&
    isRecord(v.rect) && [v.rect.x, v.rect.y, v.rect.w, v.rect.h].every(Number.isFinite) &&
    [v.contents, v.fieldName, v.exportValue].every((x) => x === undefined || typeof x === 'string')
}

function validAnnotation(v: unknown) {
  return isRecord(v) && typeof v.id === 'string' && v.id.length > 0 && isIndex(v.type) &&
    isRecord(v.rect) && isRecord(v.rect.origin) && isRecord(v.rect.size) &&
    [v.rect.origin.x, v.rect.origin.y, v.rect.size.width, v.rect.size.height].every(Number.isFinite)
}

function validOp(op: unknown): op is PdfWalOp {
  if (!isRecord(op)) return false
  switch (op.t) {
    case 'createAnnot':
      return isIndex(op.page) && validAnnotation(op.annot) &&
        (op.imageB64 === undefined || (typeof op.imageB64 === 'string' && op.imageB64.length <= Math.ceil(PDF_WAL_MAX_IMAGE_BYTES / 3) * 4))
    case 'updateAnnot':
      return isIndex(op.page) && validTarget(op.target) && validAnnotation(op.annot)
    case 'removeAnnot':
      return isIndex(op.page) && validTarget(op.target)
    case 'setNote':
      return isIndex(op.page) && validTarget(op.target) && isRecord(op.text) && [op.text.contents, op.text.modified, op.text.rich].every((x) => x === undefined || typeof x === 'string')
    case 'addReply':
      return isIndex(op.page) && validTarget(op.target) && isRecord(op.reply) && !!op.reply.id && [op.reply.id, op.reply.author, op.reply.contents, op.reply.date].every((x) => typeof x === 'string')
    case 'removeMarks':
      return isIndex(op.page) && isIndex(op.removal) && Array.isArray(op.targets) && op.targets.length > 0 && op.targets.every(validTarget)
    case 'restoreMarks':
      return isIndex(op.page) && isIndex(op.removal)
    case 'setField':
      return isIndex(op.page) && validTarget(op.target) && isRecord(op.value) && Object.keys(op.value).length === (typeof op.value.selected === 'boolean' ? 2 : 1) &&
        (typeof op.value.text === 'string' || typeof op.value.checked === 'boolean' || isIndex(op.value.option))
    case 'rotate':
      return indices(op.pages) && Number.isSafeInteger(op.turns)
    case 'movePage':
      return isIndex(op.from) && isIndex(op.to)
    case 'duplicatePage':
      return isIndex(op.page) && (op.names === undefined || (isRecord(op.names) && Object.values(op.names).every((x) => typeof x === 'string')))
    case 'insertBlank':
      return isIndex(op.at) && positive(op.width) && positive(op.height)
    case 'deletePages':
      return indices(op.indices)
    default:
      return false
  }
}

function parseDelta(raw: string): unknown[] | null {
  try {
    const parsed = JSON.parse(raw) as Partial<PdfWalDelta>
    if (!parsed || parsed.v !== PDF_WAL_VERSION || !Array.isArray(parsed.ops)) return null
    return parsed.ops
  } catch {
    return null
  }
}

/**
 * Sequentially replay crash-recovery WAL delta strings onto an opened PDFium document.
 * Never throws: malformed or failing ops are logged and stop further replay so the base
 * document (plus any ops already applied cleanly) still opens safely.
 */
export async function replayPdfWal(
  engine: PdfWalEngine,
  initialPages: PageInfo[],
  deltas: string[],
): Promise<ReplayResult> {
  let pages = initialPages
  let applied = 0
  let failed = false
  const idMap = new Map<string, string>()
  const removals = new Map<number, RemovedMarks>()

  const keyAt = (index: number): number | null => {
    if (!Number.isInteger(index) || index < 0 || index >= pages.length) return null
    return pages[index].key
  }

  outer: for (const raw of deltas) {
    const ops = parseDelta(raw)
    if (!ops) {
      console.warn('PDF crash recovery WAL: ignoring malformed delta')
      failed = true
      break
    }
    for (const op of ops) {
      if (!validOp(op)) {
        console.warn('PDF crash recovery WAL: malformed operation')
        failed = true
        break outer
      }
      try {
        switch (op.t) {
          case 'createAnnot': {
            const key = keyAt(op.page)
            if (key === null) throw new Error(`page ${op.page} out of range`)
            const image = op.imageB64 ? decodeWalImage(op.imageB64) : null
            const annot = { ...op.annot, pageIndex: op.page }
            const createdId = await engine.call('createAnnotation', [key, annot, image], { priority: Priority.action })
            if (op.annot.id && createdId && createdId !== op.annot.id) idMap.set(op.annot.id, createdId)
            applied++
            break
          }
          case 'updateAnnot': {
            const key = keyAt(op.page)
            if (key === null) throw new Error(`page ${op.page} out of range`)
            const list = await engine.call('annotations', [key], { priority: Priority.action })
            const match = resolveAnnotLocator(list, op.target, idMap)
            if (!match) throw new Error(`annotation ${op.target.id} not found on page ${op.page}`)
            await engine.call('updateAnnotation', [key, { ...op.annot, id: match.id, pageIndex: op.page }], { priority: Priority.action })
            applied++
            break
          }
          case 'removeAnnot': {
            const key = keyAt(op.page)
            if (key === null) throw new Error(`page ${op.page} out of range`)
            const list = await engine.call('annotations', [key], { priority: Priority.action })
            const match = resolveAnnotLocator(list, op.target, idMap)
            if (!match) throw new Error(`annotation ${op.target.id} not found on page ${op.page}`)
            await engine.call('removeAnnotation', [key, match.raw], { priority: Priority.action })
            applied++
            break
          }
          case 'setNote':
          case 'addReply':
          case 'removeMarks': {
            const key = keyAt(op.page)
            if (key === null) throw new Error(`page ${op.page} out of range`)
            const list = await engine.call('annotations', [key], { priority: Priority.action })
            const marks = (op.t === 'removeMarks' ? op.targets : [op.target]).map((target) => {
              const match = resolveAnnotLocator(list, target, idMap)
              if (!match) throw new Error(`annotation ${target.id} not found on page ${op.page}`)
              return { id: match.id, num: match.num }
            })
            if (op.t === 'setNote') await engine.call('setNote', [key, marks[0], op.text], { priority: Priority.action })
            else if (op.t === 'addReply') await engine.call('addReply', [key, marks[0], op.reply], { priority: Priority.action })
            else removals.set(op.removal, await engine.call('removeMarks', [key, marks], { priority: Priority.action }))
            applied++
            break
          }
          case 'restoreMarks': {
            const key = keyAt(op.page)
            const removed = removals.get(op.removal)
            if (key === null || !removed) throw new Error(`nothing to put back on page ${op.page}`)
            await engine.call('restoreMarks', [key, removed], { priority: Priority.action })
            applied++
            break
          }
          case 'setField': {
            const key = keyAt(op.page)
            if (key === null) throw new Error(`page ${op.page} out of range`)
            const list = await engine.call('annotations', [key], { priority: Priority.action })
            const match = resolveAnnotLocator(list, op.target, idMap)
            if (!match) throw new Error(`form field ${op.target.fieldName ?? op.target.id} not found on page ${op.page}`)
            await engine.call('setField', [key, match.raw, op.value], { priority: Priority.action })
            await engine.call('drawField', [key, match.raw], { priority: Priority.action }).catch((err) => console.warn('Drawing a recovered answer failed', err))
            applied++
            break
          }
          case 'rotate': {
            const keys = op.pages.map(keyAt)
            if (!keys.length || keys.some((k) => k === null)) throw new Error('rotate page index out of range')
            pages = await engine.call('rotate', [keys as number[], op.turns], { priority: Priority.action })
            applied++
            break
          }
          case 'movePage': {
            const key = keyAt(op.from)
            if (key === null || !Number.isInteger(op.to) || op.to < 0 || op.to >= pages.length) {
              throw new Error(`movePage ${op.from} -> ${op.to} out of range`)
            }
            pages = await engine.call('move', [key, op.to], { priority: Priority.action })
            applied++
            break
          }
          case 'duplicatePage': {
            const key = keyAt(op.page)
            if (key === null) throw new Error(`duplicatePage ${op.page} out of range`)
            pages = (await engine.call('duplicate', [key, op.names], { priority: Priority.action })).pages
            applied++
            break
          }
          case 'insertBlank': {
            if (!Number.isInteger(op.at) || op.at < 0 || op.at > pages.length) throw new Error(`insertBlank at ${op.at} out of range`)
            pages = await engine.call('insertBlank', [op.at, op.width, op.height], { priority: Priority.action })
            applied++
            break
          }
          case 'deletePages': {
            const keys = op.indices.map(keyAt)
            if (!keys.length || keys.some((k) => k === null)) throw new Error('deletePages index out of range')
            const res = await engine.call('deletePages', [keys as number[]], { priority: Priority.action })
            pages = res.pages
            applied++
            break
          }
          default: {
            throw new Error(`unknown op ${(op as { t?: unknown }).t}`)
          }
        }
      } catch (err) {
        console.warn('PDF crash recovery WAL replay failed:', err)
        failed = true
        break outer
      }
    }
  }

  return { pages, applied, failed }
}
