// Text recognition for scanned pages. When a PDF has pages that are only a picture, they are
// recognized in the background, nearest the page being read first. The words join the page's
// text (text/model.ts), so they can be selected, copied, highlighted and found with ⌘F. The file
// is not changed. A copy with the words in it is made by searchable.ts.

import type { OcrPageResult } from '../../lib/ocr/types'
import type { OcrLayerInput } from '../../lib/pdf/exporter'
import { unionBox } from './engine/boxes'
import { isCancelled, Priority } from './engine/client'
import type { Box, Match, PageInfo, PageTextStats } from './engine/protocol'
import type { DocStore } from './engine/store'
import { buildPageText, OCR_BASE, type RecognizedWord } from './text/model'

/**
 * A page that is mostly a picture, with little or no text of its own. Scans often carry a line or
 * two of real text (a page number, a "downloaded from" footer, a stamp), so a few lines count as
 * little. Blank pages and drawings aren't scans, nor is a page that already has a scan's invisible
 * text: it's been read, even if it has only a word or two.
 */
export function isScannedPage(stats: PageTextStats): boolean {
  return !stats.textLayer && stats.imageCoverage >= 0.3 && (stats.nonWhitespaceCount < 10 || stats.textCoverage < 0.03)
}

/** What was recognized on one page, in display points. */
export interface PageOcrText {
  /** One per word, in reading order. Their glyphs' ids are OCR_BASE plus their place in `text`. */
  words: RecognizedWord[]
  /** The words, joined by single spaces, as searched. */
  text: string
  /** Case-folded copy of `text` for instant search across all pages. */
  foldedText: string
  /** For each UTF-16 unit of `text`: the word it's in, or -1 for the spaces between words. */
  word: Int32Array
  /** Its position within that word. */
  offset: Int32Array
  /** The line each word is on. */
  line: Int32Array
  /** For each word, five numbers: where its baseline starts (x, y) and ends (x, y), and how tall the word is across it. NaN when unknown. */
  baselines: Float32Array
}

/** Hebrew and Arabic words start at the right. */
const isRtl = (text: string) => /[\p{Script=Hebrew}\p{Script=Arabic}]/u.test(text)

/** `own` is where the page's own text is: words recognized there are left out, as they're already there. */
export function pageText(result: OcrPageResult, page: Pick<PageInfo, 'width' | 'height'>, own: Box[] = []): PageOcrText {
  const sx = result.widthPx > 0 ? page.width / result.widthPx : 1
  const sy = result.heightPx > 0 ? page.height / result.heightPx : 1
  const sideways = result.detectedRotation === 90 || result.detectedRotation === 270
  const words: RecognizedWord[] = []
  const baselines: number[] = []
  let lineNo = 0
  for (const block of result.blocks) {
    for (const para of block.paragraphs) {
      for (const line of para.lines) {
        for (const word of line.words) {
          const text = word.text.trim()
          if (!text) continue
          const box = { x: word.bbox.x * sx, y: word.bbox.y * sy, w: word.bbox.w * sx, h: word.bbox.h * sy }
          if (box.w <= 0 || box.h <= 0) continue
          const cx = box.x + box.w / 2
          const cy = box.y + box.h / 2
          if (own.some((b) => cx >= b.x && cx <= b.x + b.w && cy >= b.y && cy <= b.y + b.h)) continue
          words.push({ text, box, line: lineNo, vertical: (sideways && box.h > box.w) || undefined, at: 0 })
          const { x0, y0, x1, y1 } = word.baselineLine ?? { x0: NaN, y0: NaN, x1: NaN, y1: NaN }
          const [dx, dy] = [x1 - x0, y1 - y0]
          const height = ((word.orientedHeightPx ?? NaN) * Math.hypot(dy * sx, dx * sy)) / (Math.hypot(dx, dy) || 1)
          baselines.push(x0 * sx, y0 * sy, x1 * sx, y1 * sy, height)
        }
        lineNo++
      }
    }
  }
  let text = ''
  const word: number[] = []
  const offset: number[] = []
  words.forEach((w, i) => {
    if (i) {
      text += ' '
      word.push(-1)
      offset.push(0)
    }
    w.at = text.length
    text += w.text
    for (let j = 0; j < w.text.length; j++) {
      word.push(i)
      offset.push(j)
    }
  })
  return { words, text, foldedText: fold(text), word: Int32Array.from(word), offset: Int32Array.from(offset), line: Int32Array.from(words.map((w) => w.line)), baselines: Float32Array.from(baselines) }
}

/** The recognized words as the invisible text of page `pageIndex` of a PDF (`ocr_layer.rs`). */
export function textLayer(page: Pick<PageOcrText, 'words' | 'baselines'>, pageIndex: number, size: Pick<PageInfo, 'width' | 'height'>): OcrLayerInput {
  // Hundredths of a point, which keeps a long scan's text small on its way to the worker.
  const round = (n: number) => Math.round(n * 100) / 100
  const words = page.words.map(({ text, box }, i) => {
    const [x0, y0, x1, y1, height] = page.baselines.subarray(i * 5, i * 5 + 5)
    return {
      text,
      xPt: round(box.x),
      yPt: round(box.y),
      wPt: Math.max(0.5, round(box.w)),
      hPt: Math.max(0.5, round(box.h)),
      ...(!Number.isNaN(x0) && { baselineYPt: round((y0 + y1) / 2), baselineX0Pt: round(x0), baselineY0Pt: round(y0), baselineX1Pt: round(x1), baselineY1Pt: round(y1) }),
      ...(height > 0 && { orientedHPt: Math.max(0.5, round(height)) }),
      rtl: isRtl(text),
    }
  })
  return { pageIndex, pageWidthPt: size.width, pageHeightPt: size.height, words }
}

/** The part of a recognized word covering its characters [from, to), estimated by even spacing. */
export function wordPart(word: RecognizedWord, from: number, to: number): Box {
  const n = word.text.length || 1
  const { x, y, w, h } = word.box
  if (word.vertical) return { x, y: y + (h * from) / n, w, h: (h * (to - from)) / n }
  const start = isRtl(word.text) ? n - to : from
  return { x: x + (w * start) / n, y, w: (w * (to - from)) / n, h }
}

// Curly quotes and dashes, as recognition writes them, match what's typed.
const FOLD: Record<string, string> = { '‘': "'", '’': "'", '‚': "'", '“': '"', '”': '"', '„': '"', '–': '-', '—': '-', ' ': ' ' }

/** Lower case and plain punctuation, one UTF-16 unit for one, so positions still line up. */
export function fold(text: string): string {
  let out = ''
  for (const ch of text) {
    const mapped = FOLD[ch] ?? ch.toLowerCase()
    out += mapped.length === ch.length ? mapped : ch
  }
  return out
}

/** Matches of `query` in the recognized text, with one box per line each spans. */
export function searchPageText(page: PageOcrText, query: string): Match[] {
  const needle = fold(query.trim().replace(/\s+/g, ' '))
  if (!needle) return []
  const haystack = page.foldedText
  const hits: Match[] = []
  for (let at = haystack.indexOf(needle); at !== -1; at = haystack.indexOf(needle, at + needle.length)) {
    const boxes: Box[] = []
    let lineNo = -1
    for (let i = at; i < at + needle.length; ) {
      const w = page.word[i]
      if (w === -1) {
        i++
        continue
      }
      const from = page.offset[i]
      let to = from
      while (i < at + needle.length && page.word[i] === w) {
        to++
        i++
      }
      const part = wordPart(page.words[w], from, to)
      const last = boxes[boxes.length - 1]
      if (last && page.line[w] === lineNo) boxes[boxes.length - 1] = unionBox(last, part)
      else boxes.push(part)
      lineNo = page.line[w]
    }
    if (boxes.length) hits.push({ start: OCR_BASE + at, count: needle.length, boxes })
  }
  return hits
}

/** Pixels per point to recognize at: about 220 dpi, and no side longer than 2800 pixels. */
function recognitionScale(page: PageInfo) {
  return Math.min(220 / 72, 2800 / Math.max(1, page.width, page.height))
}

export interface OcrProgress {
  done: number
  total: number
}

/**
 * Recognize `pages` one at a time, always taking the one nearest `current()` next, until all are
 * done or `signal` aborts. Each result goes to the store as soon as it's ready.
 */
export async function recognizePages(opts: {
  store: DocStore
  pages: PageInfo[]
  current: () => number
  signal: AbortSignal
  onProgress: (progress: OcrProgress | null) => void
  onPage: (page: PageInfo) => void
}): Promise<void> {
  const { store, signal, onProgress, onPage } = opts
  const remaining = opts.pages.slice()
  const total = remaining.length
  if (!total) return
  onProgress({ done: 0, total })
  const [{ OcrClient }, { availableLangs }] = await Promise.all([import('../../lib/ocr/client'), import('../../lib/ocr/packs')])
  const client = new OcrClient()
  let failures = 0
  try {
    const langs = await availableLangs(signal)
    while (remaining.length && !signal.aborted) {
      const here = opts.current()
      const indexOf = (p: PageInfo) => store.pages.findIndex((q) => q.key === p.key)
      remaining.sort((a, b) => Math.abs(indexOf(a) - here) - Math.abs(indexOf(b) - here))
      const page = remaining[0]
      try {
        const gray = await store.engine.call('renderGrayscale', [page.key, recognitionScale(page), null], { priority: Priority.ocr, signal })
        const [result, own] = await Promise.all([
          client.recognize({ data: new Uint8Array(gray.data), width: gray.width, height: gray.height, channels: 1, transfer: true }, { langs, signal }),
          store.engine.call('glyphs', [page.key], { priority: Priority.ocr, signal }),
        ])
        signal.throwIfAborted()
        const lines = buildPageText(own, [], page.width, page.height).lines
        store.setOcr(page, pageText(result, page, lines.map((line) => line.box)))
        onPage(page)
        remaining.shift()
      } catch (err) {
        if (signal.aborted || isCancelled(err)) return
        // A pack that changed under us is worth another try; a page that won't read is skipped.
        console.warn('Text recognition failed', err)
        if (++failures < 3) continue
        remaining.shift()
      }
      failures = 0
      onProgress({ done: total - remaining.length, total })
    }
  } finally {
    client.dispose()
    if (!signal.aborted) onProgress(null)
  }
}
