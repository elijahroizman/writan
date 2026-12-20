// Compact, forward-only write-ahead log (WAL) for PDF crash recovery.
// Records lightweight JSON deltas for annotations, form edits, and page operations so background
// crash recovery appends a few hundred bytes to IndexedDB instead of running FPDF_SaveAsCopy on
// the PDFium worker. Structural or oversized operations invalidate the journal so recovery.ts
// falls back to a full snapshot only when necessary.

import type { PdfAnnotationObject, PdfWidgetAnnoObject } from '@embedpdf/models'
import { Priority, type Annot, type Api, type Box, type PageInfo } from './engine/protocol'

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

export type PdfFieldValue = { text: string } | { checked: boolean } | { option: number }

export type PdfWalOp =
  | { t: 'createAnnot'; page: number; annot: PdfAnnotationObject; imageB64?: string }
  | { t: 'updateAnnot'; page: number; target: AnnotLocator; annot: PdfAnnotationObject }
  | { t: 'removeAnnot'; page: number; target: AnnotLocator }
  | { t: 'setField'; page: number; target: AnnotLocator; value: PdfFieldValue }
  | { t: 'rotate'; pages: number[]; turns: number }
  | { t: 'movePage'; from: number; to: number }
  | { t: 'duplicatePage'; page: number }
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
  /** Bounded cache of small created stamp images (annotId -> base64) so undo-of-delete stays replayable. */
  private stampImages = new Map<string, string>()
  private stampBytes = 0
  private static readonly MAX_STAMP_ENTRIES = 64
  private static readonly MAX_STAMP_BYTES = 4 * 1024 * 1024

  record(op: PdfWalOp): void {
    if (this.invalidated) return
    this.pending.push(op)
  }

  invalidate(): void {
    this.pending = []
    this.invalidated = true
  }

  reset(): void {
    this.pending = []
    this.invalidated = false
  }

  clearCache(): void {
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

function rectDistance(a: Box, b: Box): number {
  return Math.abs(a.x - b.x) + Math.abs(a.y - b.y) + Math.abs(a.w - b.w) + Math.abs(a.h - b.h)
}

/**
 * Resolve a recorded annotation/widget locator against the live annotations on a page.
 * Newly created annotations (and existing ones with `/NM`) match by exact id; pre-existing
 * annotations without `/NM` receive fresh UUIDs on reload, so we match by type, field identity,
 * and rect and record the id remap for subsequent ops in the same replay.
 */
export function resolveAnnotLocator(list: Annot[], target: AnnotLocator, idMap: Map<string, string>): Annot | null {
  const mappedId = idMap.get(target.id) ?? target.id
  const byId = list.find((a) => a.id === mappedId)
  if (byId) return byId

  let best: Annot | null = null
  let bestDist = Infinity
  for (const a of list) {
    if (a.type !== target.type) continue
    if (target.fieldName !== undefined && a.field?.name !== target.fieldName) continue
    if (target.exportValue !== undefined && (a.raw as { exportValue?: unknown }).exportValue !== target.exportValue) continue
    const d = rectDistance(a.box, target.rect)
    if (d > RECT_EPS * 4) continue
    // Prefer exact contents match when available.
    const contentsPenalty =
      target.contents !== undefined && (a.raw as { contents?: unknown }).contents !== target.contents ? 1 : 0
    const score = d + contentsPenalty * 10
    if (score < bestDist) {
      bestDist = score
      best = a
    }
  }
  if (best && target.id) idMap.set(target.id, best.id)
  return best
}

export interface ReplayResult {
  pages: PageInfo[]
  applied: number
  failed: boolean
}

function parseDelta(raw: string): PdfWalOp[] | null {
  try {
    const parsed = JSON.parse(raw) as Partial<PdfWalDelta>
    if (!parsed || parsed.v !== PDF_WAL_VERSION || !Array.isArray(parsed.ops)) return null
    return parsed.ops as PdfWalOp[]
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
          case 'setField': {
            const key = keyAt(op.page)
            if (key === null) throw new Error(`page ${op.page} out of range`)
            const list = await engine.call('annotations', [key], { priority: Priority.action })
            const match = resolveAnnotLocator(list, op.target, idMap)
            if (!match) throw new Error(`form field ${op.target.fieldName ?? op.target.id} not found on page ${op.page}`)
            await engine.call('setField', [key, match.raw, op.value], { priority: Priority.action })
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
            pages = await engine.call('duplicate', [key], { priority: Priority.action })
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
        console.warn('PDF crash recovery WAL replay failed:', op.t, err)
        failed = true
        break outer
      }
    }
  }

  return { pages, applied, failed }
}
