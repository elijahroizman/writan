import { TesseractEngine } from './tesseract'
import { ensurePacks, normalizeOcrLangs, ocrPackRevision, useOcrPacks } from './packs'
import { recognizeWithSystem, SYSTEM_OCR } from './system'
import type { OcrPageInput, OcrPageResult, OcrRecognizeOptions } from './types'

const IDLE_MS = 30_000

type FakeEngine = (page: OcrPageInput, options: OcrRecognizeOptions) => OcrPageResult | Promise<OcrPageResult>

function fakeEngine(): FakeEngine | undefined {
  if (import.meta.env.VITE_TEST_HOOKS) {
    return (window as Window & { __ocrFakeEngine?: FakeEngine }).__ocrFakeEngine
  }
}

/** Reads pages one at a time, with the system's recognition on macOS and Windows and Tesseract elsewhere. */
export class OcrClient {
  private tesseract?: TesseractEngine
  private idleTimer?: ReturnType<typeof setTimeout>
  private active?: AbortController
  private jobs = new Set<AbortController>()
  private tail: Promise<void> = Promise.resolve()

  recognize(page: OcrPageInput, options: OcrRecognizeOptions = {}): Promise<OcrPageResult> {
    return new Promise((resolve, reject) => {
      const langs = normalizeOcrLangs(options.langs ?? useOcrPacks.getState().selectedLangs)
      const controller = new AbortController()
      const signal = controller.signal
      const source = options.signal
      const cancel = () => controller.abort(source?.reason)
      if (source?.aborted) {
        reject(source.reason)
        return
      }
      source?.addEventListener('abort', cancel, { once: true })
      this.jobs.add(controller)
      const finish = () => {
        source?.removeEventListener('abort', cancel)
        this.jobs.delete(controller)
      }
      signal.addEventListener('abort', () => {
        if (this.active === controller) this.stopEngine()
        finish()
        reject(signal.reason)
      }, { once: true })

      this.tail = this.tail.then(async () => {
        if (signal.aborted) return
        this.active = controller
        clearTimeout(this.idleTimer)
        try {
          const fake = fakeEngine()
          const result = fake
            ? await fake(page, { langs, signal })
            : SYSTEM_OCR
              ? await recognizeWithSystem(page, langs)
              : await (this.tesseract ??= new TesseractEngine()).recognize(page, {
                key: langs.join('+'),
                revision: ocrPackRevision,
                load: () => ensurePacks(langs, signal),
              }, signal)
          signal.throwIfAborted()
          resolve(result)
        } catch (error) {
          reject(error)
        } finally {
          finish()
          this.active = undefined
          if (this.tesseract?.running) this.idleTimer = setTimeout(() => this.stopEngine(), IDLE_MS)
        }
      })
    })
  }

  private stopEngine() {
    clearTimeout(this.idleTimer)
    this.tesseract?.stop()
  }

  dispose(): void {
    for (const controller of this.jobs) controller.abort(new DOMException('OCR client was disposed.', 'AbortError'))
    this.stopEngine()
  }
}
