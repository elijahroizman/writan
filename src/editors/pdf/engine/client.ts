// Main-thread side of the PDFium worker. Each open PDF gets its own worker, so closing a tab
// hands all of its memory back; the compiled WebAssembly module is shared between them.

import wasmUrl from '@embedpdf/pdfium/pdfium.wasm?url'
import type { Api, Bitmap, Boot, FontAnswer, FontAsk, Method, OpenResult, PageFont, Request, Response, UndrawnText } from './protocol'
import { Priority } from './protocol'

export { Priority }

/** How long to wait for fonts: past this, a PDF opens without them, and typed text stays undrawn. */
const FONT_WAIT_MS = 10_000

async function inTime<T>(work: Promise<T>): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined
  const late = new Promise<never>((_, reject) => (timer = setTimeout(() => reject(new Error('The fonts took too long')), FONT_WAIT_MS)))
  return Promise.race([work, late]).finally(() => clearTimeout(timer))
}

/** What copies the document or part of it, so the text of the edits so far has to be drawn first. */
const COPIES = new Set<Method>(['save', 'extract', 'flatten', 'duplicate', 'deletePages'])

export class Cancelled extends Error {
  constructor() {
    super('cancelled')
  }
}

/** Open engines, for automated checks in test builds (window.__pdfEngines). */
const testEngines = new Set<PdfEngine>()
if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) Object.assign(window, { __pdfEngines: testEngines })

let compiled: Promise<WebAssembly.Module | undefined> | null = null
let runningWorkers = 0

/** The compiled module is big; let it go when no PDF has a worker running. */
function workerStopped() {
  if (--runningWorkers === 0) compiled = null
}

function compileOnce() {
  compiled ??= (async () => {
    try {
      return await WebAssembly.compileStreaming(fetch(wasmUrl))
    } catch {
      try {
        return await WebAssembly.compile(await (await fetch(wasmUrl)).arrayBuffer())
      } catch {
        return undefined // the worker fetches it itself
      }
    }
  })()
  return compiled
}

type Pending = { resolve: (v: unknown) => void; reject: (e: unknown) => void; done?: () => void }

function startWorker() {
  runningWorkers++
  // The worker script loads while the WebAssembly compiles.
  const worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'pdfium' })
  void compileOnce().then((module) => {
    const boot: Boot = { boot: true, module, wasmUrl: new URL(wasmUrl, location.href).href }
    worker.postMessage(boot)
  })
  return worker
}

export class PdfEngine {
  private worker: Worker | null
  private pending = new Map<number, Pending>()
  private seq = 0
  private destroyed = false
  /** While suspended there's no worker; the next call starts one and reopens these bytes. */
  private suspended: { bytes: Uint8Array; password: string; onResume: (r: OpenResult) => void } | null = null
  private resuming: Promise<void> | null = null
  /** Called once for letters someone typed that no font has, so the PDF can't show them. */
  onMissingLetters: ((letters: string) => void) | null = null
  private told = new Set<string>()
  /** Called once, with some of the letters, when a page has text that can't be drawn: its font isn't in the file, and none here has it. */
  onBlankText: ((letters: string) => void) | null = null
  /**
   * Settles once the text of the edits so far is drawn, which can take a font from the computer.
   * The edits themselves are in by then, so more can be made: only what COPIES the text waits for this.
   */
  drawing: Promise<void> | null = null
  /** The pages that text is on, by key. */
  private undrawnOn = new Set<number>()
  /** How many edits, saves and other things the person asked for the worker still has to do. */
  acting = 0
  /** When the last of those began or ended. */
  lastAction = 0

  /** Whether the worker still has something to answer. */
  get busy() {
    return this.pending.size > 0
  }

  private constructor(worker: Worker) {
    this.worker = worker
    this.attach(worker)
  }

  private attach(worker: Worker) {
    worker.onmessage = (e: MessageEvent<Response | FontAsk>) => {
      if ('ask' in e.data) void this.giveFonts(worker, e.data)
      else this.onResponse(e.data)
    }
    worker.onerror = (e) => {
      const err = new Error(e.message || 'The PDF engine stopped unexpectedly.')
      for (const p of this.pending.values()) p.reject(err)
      this.pending.clear()
      this.acting = 0
    }
  }

  static async create(): Promise<PdfEngine> {
    const engine = new PdfEngine(startWorker())
    if (import.meta.env.DEV || import.meta.env.VITE_TEST_HOOKS) testEngines.add(engine)
    return engine
  }

  /** Whether the next call would have to start a worker and open the file again. */
  get asleep() {
    return !!this.suspended
  }

  /**
   * Stop the worker and hand all its memory back (for a background tab with nothing unsaved).
   * It comes back by itself, reopening `bytes`, the next time anything is asked of it.
   */
  suspend(bytes: Uint8Array, password: string, onResume: (r: OpenResult) => void) {
    if (this.destroyed || this.suspended || !this.worker) return
    this.worker.terminate()
    this.worker = null
    workerStopped()
    for (const p of this.pending.values()) p.reject(new Cancelled())
    this.pending.clear()
    this.acting = 0
    this.suspended = { bytes, password, onResume }
  }

  private resume() {
    this.resuming ??= (async () => {
      const s = this.suspended!
      const worker = startWorker()
      if (this.destroyed) {
        worker.terminate()
        return workerStopped()
      }
      this.worker = worker
      this.attach(worker)
      this.suspended = null
      const result = await this.call('open', [s.bytes.slice().buffer, s.password])
      s.onResume(result)
    })().finally(() => {
      this.resuming = null
    })
    return this.resuming
  }

  async call<M extends Method>(method: M, args: Parameters<Api[M]>, opts: { priority?: number; signal?: AbortSignal } = {}): Promise<Awaited<ReturnType<Api[M]>>> {
    if (COPIES.has(method)) while (this.drawing) await this.drawing
    if (this.destroyed) throw new Cancelled()
    if (this.suspended || (this.resuming && method !== 'open')) await this.resume()
    return this.send(method, args, opts)
  }

  /** What to wait for before showing any of these pages again, if some text on them isn't drawn yet. */
  drawingOn(keys: number[]): Promise<void> | null {
    return keys.some((key) => this.undrawnOn.has(key)) ? this.drawing : null
  }

  private send<M extends Method>(method: M, args: Parameters<Api[M]>, opts: { priority?: number; signal?: AbortSignal }): Promise<Awaited<ReturnType<Api[M]>>> {
    const worker = this.worker
    if (this.destroyed || !worker) return Promise.reject(new Cancelled())
    const { priority = Priority.action, signal } = opts
    if (signal?.aborted) return Promise.reject(new Cancelled())
    const id = ++this.seq
    const act = (n: number) => {
      if (priority !== Priority.action) return
      this.acting += n
      this.lastAction = performance.now()
    }
    act(1)
    return new Promise((resolve, reject) => {
      const onAbort = () => {
        if (!this.pending.delete(id)) return
        act(-1)
        // Drop it from the worker's queue. If it's already running, its result is thrown away.
        worker.postMessage({ cancel: id } satisfies Request)
        reject(new Cancelled())
      }
      signal?.addEventListener('abort', onAbort, { once: true })
      this.pending.set(id, {
        resolve: resolve as (v: unknown) => void,
        reject,
        done: () => {
          act(-1)
          signal?.removeEventListener('abort', onAbort)
        },
      })
      const transfer = args.filter((a): a is ArrayBuffer => a instanceof ArrayBuffer)
      try {
        worker.postMessage({ id, method, args, priority } satisfies Request, transfer)
      } catch (err) {
        this.pending.get(id)?.done?.()
        this.pending.delete(id)
        reject(err)
      }
    })
  }

  private onResponse(res: Response) {
    const p = this.pending.get(res.id)
    this.pending.delete(res.id)
    if (res.blank) {
      const tell = this.onBlankText
      this.onBlankText = null
      tell?.(res.blank)
    }
    if (!p) {
      // Cancelled after the worker had started: free any bitmap it sent.
      discardBitmap(res.result as Bitmap | undefined)
      return
    }
    p.done?.()
    if (res.error) {
      if (res.error.code === -1) p.reject(new Cancelled())
      else p.reject(Object.assign(new Error(res.error.message), { code: res.error.code }))
    } else {
      if (res.undrawn) {
        const all = Promise.all([this.drawing, this.drawText(res.undrawn)]).then(() => {
          if (this.drawing !== all) return
          this.drawing = null
          this.undrawnOn.clear()
        })
        for (const { key } of res.undrawn) this.undrawnOn.add(key)
        this.drawing = all
      }
      p.resolve(res.result)
    }
  }

  /** Answers the worker, which waits to open a file until it has the fonts its text needs, or none. */
  private async giveFonts(worker: Worker, { ask, charsets, make }: FontAsk) {
    let fonts: PageFont[] = []
    let made: FontAnswer['made'] = []
    try {
      ;[fonts, made] = await inTime(import('./missingFonts').then((m) => Promise.all([m.findPageFonts(charsets), m.makeFonts(make)])))
    } catch (err) {
      console.warn('No fonts for this PDF', err)
    }
    if (this.worker === worker) worker.postMessage({ answer: ask, fonts, made } satisfies FontAnswer)
  }

  /** Draw what edits wrote. It stays written even when it can't be drawn. */
  private async drawText(texts: UndrawnText[]) {
    let missing: string
    try {
      const made = await inTime(import('./textDrawing').then((m) => m.drawTexts(texts)))
      await this.call('drawText', [made.drawings])
      missing = made.missing
    } catch (err) {
      if (err instanceof Cancelled) return
      console.error('Drawing text failed', err)
      missing = texts.map((t) => t.box.text.replace(/[\0-\xff]/g, '')).join('')
    }
    const letters = [...new Set(missing)].filter((c) => !this.told.has(c))
    for (const c of letters) this.told.add(c)
    if (letters.length) this.onMissingLetters?.(letters.join(''))
  }

  destroy() {
    if (this.destroyed) return
    this.destroyed = true
    this.suspended = null
    testEngines.delete(this)
    if (this.worker) {
      this.worker.terminate()
      workerStopped()
    }
    this.worker = null
    for (const p of this.pending.values()) p.reject(new Cancelled())
    this.pending.clear()
  }
}

/** Free a bitmap that arrived too late to be used. */
export function discardBitmap(bitmap: Bitmap | undefined) {
  for (const band of bitmap?.bands ?? []) band.image?.close()
}

export const isCancelled = (err: unknown) => err instanceof Cancelled
