// What macOS and Windows builds get for tesseract.ts: they read with the system's own text
// recognition (system.ts), so they carry neither Tesseract nor its English data.

import type { OcrPageResult } from './types'
import type { TesseractPacks } from './tesseract'

export type { TesseractPacks }

export const englishPackUrl = ''

export class TesseractEngine {
  readonly running = false

  recognize(_page: unknown, _packs: TesseractPacks, _signal: AbortSignal): Promise<OcrPageResult> {
    return Promise.reject(new Error('This build reads text with the system’s own recognition.'))
  }

  stop(): void {}
}
