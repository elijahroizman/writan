// Shared lifecycle for the WebAssembly document engines (Word, Slides, Sheets): stylesheet,
// media cache, font-change subscription, listener notifications, save and teardown.

import { onFontsChanged, withFonts } from './host'
import { holdEngine, type EngineKind } from './load'
import type { Painted } from './painter'
import { MediaCache, StyleSheet } from './paint'

export interface WasmDocBase {
  media(id: string): Uint8Array | undefined
  mediaType(id: string): string | undefined
  fontsChanged(): void
  /** What the last undo or redo left as it is, since someone else changed the same thing after:
   * 0 for nothing, 1 for some of the change it undid, 2 for all of one, so it went on to the next, and 3 when
   * that's for what it needs, which the document hasn't got any more. */
  undoStays(): number
  save(): Uint8Array
  free(): void
}

let styleSheetCount = 0

export interface EngineBaseOptions {
  /** Fallback MIME type when `doc.mediaType(id)` is missing. */
  defaultMediaType?: string
  /** Optional custom resolver before reading from the WASM package (e.g. lazy LaTeX math). */
  resolveMedia?: (id: string, late: () => void) => { bytes: Uint8Array; type: string } | null | undefined
  /** Runs when a lazily converted/rendered picture arrives, before notifying listeners. */
  onLateMedia?: () => void
  /** Runs when loaded fonts change, after remeasuring the stylesheet and notifying the WASM doc. */
  onFonts: () => void
}

export abstract class OfficeEngineBase<TDoc extends WasmDocBase> implements Painted {
  abstract readonly kind: EngineKind
  /** Set while the document is shared (collab/session.ts): hears about every change, to send it. */
  collab: { changed(): void } | null = null
  /** Set for a tab's document (collab/useShared.ts): hears when undo found nothing to take back. */
  nothingToUndo: (() => void) | null = null
  /** Set with it: hears when undo or redo left a change as it is (`all` of one, or some), since
   * someone else changed the same thing after or what it needs is `gone`, and whether it did something else (`done`). */
  undoLeft: ((cmd: 'undo' | 'redo', all: boolean, done: boolean, gone: boolean) => void) | null = null
  readonly doc: TDoc
  readonly styles: StyleSheet
  readonly media: MediaCache
  /** Goes up on every change, selection included: what React subscribes to. */
  tick = 0
  protected listeners = new Set<() => void>()
  disposed = false
  /** How much of its revision is new layouts, for fonts or drawing code that arrived, and what `editRevision` stays at during one. */
  private relaid = 0
  private relaying: number | null = null
  private stopFonts: () => void
  private release: () => void

  protected constructor(doc: TDoc, release: () => void, stylePrefix: string, opts: EngineBaseOptions) {
    this.doc = doc
    this.release = release
    this.styles = new StyleSheet(`${stylePrefix}${++styleSheetCount}s`)
    const late = () => {
      if (this.disposed) return
      opts.onLateMedia?.()
      this.notify()
    }
    const defaultType = opts.defaultMediaType ?? 'image/png'
    this.media = new MediaCache((id) => {
      if (opts.resolveMedia) {
        const hit = opts.resolveMedia(id, late)
        if (hit !== undefined) return hit
      }
      const bytes = this.doc.media(id)
      return bytes ? { bytes, type: this.doc.mediaType(id) ?? defaultType } : null
    }, late)
    this.stopFonts = onFontsChanged(() => {
      if (this.disposed) return
      this.relay(() => {
        this.onBeforeFontRefresh()
        this.styles.remeasure()
        this.doc.fontsChanged()
        opts.onFonts()
      })
    })
  }

  /** Lays the document out again through `f`, which changes nothing about it. */
  protected relay(f: () => void) {
    const before = (this.relaying = this.editRevision)
    try {
      f()
    } finally {
      this.relaid = this.drawRevision - before
      this.relaying = null
    }
  }

  /** Goes up whenever something may draw differently. */
  protected abstract get drawRevision(): number

  protected abstract refresh(): void

  /** Refreshes the views when `changed` is set, and gives it back. */
  protected refreshIf<T>(changed: T): T {
    if (changed) this.refresh()
    return changed
  }

  /** Goes up with every change to the document, but not when a font arrives and it's only laid out again: what tells whether to save. */
  get editRevision() {
    return this.relaying ?? this.drawRevision - this.relaid
  }

  subscribe = (f: () => void) => {
    this.listeners.add(f)
    return () => {
      this.listeners.delete(f)
    }
  }

  getTick = () => this.tick

  protected notify(emitCollab = false) {
    this.tick++
    for (const f of this.listeners) f()
    if (emitCollab) this.collab?.changed()
  }

  /** A command `cmd` answered `out`: an undo that took nothing back, or not all, is told on. */
  protected ran(cmd: string, out: unknown) {
    if (cmd === 'undo' || cmd === 'redo') {
      const stays = this.doc.undoStays()
      if (stays) this.undoLeft?.(cmd, stays > 1, out === true, stays === 3)
    }
    if (cmd === 'undo' && out !== true) this.nothingToUndo?.()
  }

  /**
   * What `read` gives, laid out with every font it needs: for what reads the document once, such
   * as an export. Fonts load on first use, and the editor draws again when one arrives.
   */
  withFonts<T>(read: () => T): Promise<T> {
    return withFonts(() => {
      if (this.disposed) throw new Error('The document closed.')
      return read()
    })
  }

  /** Whether the code of the commands that load on demand is here (engine/onDemand.ts). */
  get commandsHere(): boolean {
    return true
  }

  loadCommands(): Promise<void> {
    return Promise.resolve()
  }

  /** What's selected, as something to compare. */
  get selectionKey(): string {
    return ''
  }

  /** Null, and `paintFormat` false, while `commandsHere` is false. */
  abstract copyFormat(): string | null
  abstract paintFormat(look: string, elsewhere: boolean): boolean

  protected onBeforeFontRefresh() {}

  protected beforeDispose() {}

  save(): Uint8Array {
    return this.doc.save()
  }

  dispose() {
    this.disposed = true
    this.beforeDispose()
    this.stopFonts()
    this.styles.dispose()
    this.media.dispose()
    this.listeners.clear()
    try {
      this.doc.free()
    } finally {
      this.release()
    }
  }
}

/** Holds a format's WASM module while opening a document of it, cleaning up on any failure. */
export async function openHeldEngine<T extends { dispose(): void }>(
  kind: EngineKind,
  build: (release: () => void, track: (engine: T) => T, trackDoc: <D extends { free(): void }>(doc: D) => D) => Promise<T>,
): Promise<T> {
  const release = holdEngine(kind)
  let engine: T | undefined
  let rawDoc: { free(): void } | undefined
  try {
    return await build(
      release,
      (e) => {
        engine = e
        rawDoc = undefined
        return e
      },
      (doc) => {
        rawDoc = doc
        return doc
      },
    )
  } catch (err) {
    // A wrapper that failed its first layout still listens for fonts; dispose releases it.
    // A raw WASM doc created before the wrapper also needs freeing.
    try {
      if (engine) engine.dispose()
      else rawDoc?.free()
    } finally {
      release()
    }
    throw err
  }
}
