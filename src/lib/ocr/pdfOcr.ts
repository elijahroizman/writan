import { type PdfEngine, Priority } from '../../editors/pdf/engine/client'
import type { GrayBitmap, PageInfo } from '../../editors/pdf/engine/protocol'
import { pageText, textLayer } from '../../editors/pdf/ocr'
import { decodeImageToRgba, exportImageToPdf } from '../pdf/exporter'
import { OcrClient } from './client'
import type { OcrPageResult } from './types'

export interface PdfOcrProgress {
  done: number
  total: number
  pageIndex: number
}

export interface PdfOcrOptions {
  engine: PdfEngine
  pages: PageInfo[]
  /** The pages to recognize, by their place in `pages`. */
  indices: number[]
  langs: string[]
  onProgress?: (progress: PdfOcrProgress) => void
  signal?: AbortSignal
}

export interface ImageOcrResult {
  page: OcrPageResult
  buildSearchablePdf: (signal?: AbortSignal) => Promise<Uint8Array>
}

const PX_TO_PT = 72 / 96

/** Recognizes pages of a PDF that's open in `engine`, drawing each one while the one before is read. */
export async function recognizePdfPages({ engine, pages, indices, langs, onProgress, signal }: PdfOcrOptions): Promise<OcrPageResult[]> {
  const client = new OcrClient()
  const draw = (index: number): Promise<GrayBitmap> => {
    const { key, width, height } = pages[index]
    return engine.call('renderGrayscale', [key, Math.min(220 / 72, 2800 / Math.max(1, width, height)), null], { priority: Priority.ocr, signal })
  }
  const results: OcrPageResult[] = []
  let next: Promise<GrayBitmap> | undefined
  try {
    for (const [step, pageIndex] of indices.entries()) {
      signal?.throwIfAborted()
      onProgress?.({ done: step, total: indices.length, pageIndex })
      const gray = await (next ?? draw(pageIndex))
      next = step + 1 < indices.length ? draw(indices[step + 1]) : undefined
      next?.catch(() => {})
      const { width: widthPt, height: heightPt } = pages[pageIndex]
      results.push(await client.recognize(
        { data: new Uint8Array(gray.data), width: gray.width, height: gray.height, channels: 1, transfer: true, pageIndex, widthPt, heightPt },
        { langs, signal },
      ))
    }
    return results
  } finally {
    client.dispose()
  }
}

export async function ocrImageBytes(
  bytes: Uint8Array,
  nameOrMime: string,
  langs: string[],
  signal?: AbortSignal,
): Promise<ImageOcrResult> {
  signal?.throwIfAborted?.()
  const rgba = await decodeImageToRgba(bytes, nameOrMime)
  const widthPt = Math.max(72, rgba.width * PX_TO_PT)
  const heightPt = Math.max(72, rgba.height * PX_TO_PT)
  const client = new OcrClient()
  try {
    const page = await client.recognize(
      {
        data: rgba.data,
        width: rgba.width,
        height: rgba.height,
        pageIndex: 0,
        widthPt,
        heightPt,
      },
      { langs, signal },
    )
    return {
      page,
      buildSearchablePdf: async (buildSignal?: AbortSignal) => {
        const size = { width: widthPt, height: heightPt }
        const layer = textLayer(pageText(page, size), 0, size)
        return await exportImageToPdf(bytes, nameOrMime, layer, buildSignal)
      },
    }
  } finally {
    client.dispose()
  }
}
