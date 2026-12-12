// Tesseract in a worker (worker.ts), the text recognition of Linux and the web. macOS and Windows
// builds read with the system's own (system.ts) and get tesseractStub.ts in its place, so they
// carry neither the engine nor its English data (vite.config.ts, `virtual:tesseract`).

import type { OcrPageInput, OcrPageResult } from './types'
import type { OcrWorkerCall, OcrWorkerReply } from './worker'
import englishUrl from './eng.traineddata?url'

/** The English data that ships with the app. */
export const englishPackUrl: string = englishUrl

type WorkerSuccess = Exclude<OcrWorkerReply, { kind: 'error' }>

export interface TesseractPacks {
  /** Names the languages, so a change starts the engine again. */
  key: string
  /** Changes when installed packs can have changed (packs.ts `ocrPackRevision`). */
  revision: () => number
  load: () => Promise<{ code: string; bytes: Uint8Array }[]>
}

export class TesseractEngine {
  private worker?: Worker
  private initialized?: { key: string; revision: number }
  private nextId = 0

  get running(): boolean {
    return !!this.worker
  }

  async recognize(page: OcrPageInput, packs: TesseractPacks, signal: AbortSignal): Promise<OcrPageResult> {
    const revision = packs.revision()
    if (this.initialized?.key !== packs.key || this.initialized.revision !== revision) {
      this.stop()
      const loaded = await packs.load()
      signal.throwIfAborted()
      this.worker = new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'writan-ocr' })
      try {
        const ready = await this.call({ kind: 'initialize', packs: loaded }, loaded.map(({ bytes }) => bytes.buffer), signal)
        if (ready.kind !== 'ready') throw new Error('Unexpected OCR worker response.')
        if (revision !== packs.revision()) throw new Error('OCR language packs changed. Try recognizing the page again.')
        this.initialized = { key: packs.key, revision }
      } catch (error) {
        this.stop()
        throw error
      }
    }
    const canTransfer =
      !!page.transfer &&
      page.data.byteOffset === 0 &&
      page.data.byteLength === page.data.buffer.byteLength &&
      page.data.buffer instanceof ArrayBuffer
    // Copy by default so callers retain their original pixels; transfer straight when explicitly owned.
    const data = canTransfer ? page.data : new Uint8Array(page.data)
    // ImageData exposes width and height on its prototype.
    const { width, height, channels, pageIndex, widthPt, heightPt } = page
    const reply = await this.call({
      kind: 'recognize', page: { data, width, height, channels, pageIndex, widthPt, heightPt },
    }, [data.buffer], signal)
    if (reply.kind !== 'result') throw new Error('Unexpected OCR worker response.')
    return reply.page
  }

  private call(request: OcrWorkerCall, transfers: Transferable[], signal: AbortSignal): Promise<WorkerSuccess> {
    return new Promise((resolve, reject) => {
      signal.throwIfAborted()
      const worker = this.worker
      if (!worker) throw new Error('OCR worker is unavailable.')
      const id = ++this.nextId
      const abort = () => settle(() => reject(signal.reason))
      const failed = (event: Event) => settle(() => {
        this.stop()
        const message = 'message' in event && typeof event.message === 'string' ? event.message : ''
        reject(new Error(message || 'The OCR worker stopped unexpectedly.'))
      })
      const received = ({ data }: MessageEvent<OcrWorkerReply>) => {
        if (data.id !== id) return
        settle(() => {
          if (data.kind === 'error') reject(new Error(data.message))
          else resolve(data)
        })
      }
      function settle(finish: () => void) {
        signal.removeEventListener('abort', abort)
        worker?.removeEventListener('message', received)
        worker?.removeEventListener('error', failed)
        worker?.removeEventListener('messageerror', failed)
        finish()
      }
      signal.addEventListener('abort', abort, { once: true })
      worker.addEventListener('message', received)
      worker.addEventListener('error', failed)
      worker.addEventListener('messageerror', failed)
      try {
        worker.postMessage({ id, ...request }, transfers)
      } catch (error) {
        settle(() => reject(error))
      }
    })
  }

  stop(): void {
    this.worker?.terminate()
    this.worker = undefined
    this.initialized = undefined
  }
}
