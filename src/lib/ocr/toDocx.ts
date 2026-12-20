import { ocrToDocxOffThread } from '../convertClient'
import type { OcrDocumentInput, OcrPageResult } from './types'

function orderedPages(pages: readonly OcrPageResult[]): OcrPageResult[] {
  return [...pages].sort((a, b) => a.pageIndex - b.pageIndex)
}

export function ocrResultsToPlainText(pages: readonly OcrPageResult[]): string {
  return orderedPages(pages).map(page => page.text.trim() || page.blocks
    .flatMap(block => block.paragraphs)
    .map(paragraph => paragraph.text.trim() || paragraph.lines.map(line => line.text.trim()).filter(Boolean).join('\n'))
    .filter(Boolean).join('\n\n')).filter(Boolean).join('\n\n')
}

/**
 * `page`: the size in points to set the document on (a scanned PDF's own); Word's default
 * otherwise. Built in the conversion worker, so a long scan doesn't freeze the app.
 */
export async function ocrResultsToDocx(pages: readonly OcrPageResult[], title?: string, page?: { width: number; height: number }, signal?: AbortSignal): Promise<Uint8Array> {
  const input: OcrDocumentInput = { title, pages: [...pages], page }
  return ocrToDocxOffThread(JSON.stringify(input), signal)
}
