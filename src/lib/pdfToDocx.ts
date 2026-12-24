// PDF to an editable Word document, as Word opens a PDF: each page's text with its fonts, sizes
// and colours, its pictures and tables, rebuilt into paragraphs in reading order. Pages that are
// scans have their text recognized. The layout comes from PDFium (`layout` in the PDF worker),
// and the document from the conversion worker (`crates/office-convert-wasm/src/pdf_docx.rs`).

import { missingFont, replacementFont } from '../check/fonts'
import { host, loadFonts } from '../engine/host'
import { PdfEngine, Priority } from '../editors/pdf/engine/client'
import type { LayoutPicture, PageInfo, PageLayout } from '../editors/pdf/engine/protocol'
import { isScannedPage } from '../editors/pdf/ocr'
import type { OcrPageResult } from './ocr/types'
import { pdfToDocxOffThread } from './convertClient'

export interface PdfToDocxOptions {
  pdfBytes: Uint8Array
  password?: string
  /** The layers switched on screen. What hidden layers hold is left out. */
  layers?: Record<number, boolean>
  title?: string
  signal?: AbortSignal
  onProgress?: (message: string) => void
  /** Recognizes the text of the given pages (scans) with the conversion's own PDF engine. */
  recognize?: (engine: PdfEngine, pages: PageInfo[], indices: number[]) => Promise<OcrPageResult[]>
}

interface PictureOut {
  x: number
  y: number
  w: number
  h: number
  offset: number
  length: number
  contentType: string
  figure: boolean
}

/** `ocr`: read off a picture (recognized, or a scan's invisible text layer). */
type FragmentOut = PageLayout['fragments'][number] & { ocr?: boolean }

interface PageOut {
  width: number
  height: number
  fragments: FragmentOut[]
  rules: PageLayout['rules']
  boxes: PageLayout['boxes']
  pictures: PictureOut[]
}

export async function pdfToDocx(opts: PdfToDocxOptions): Promise<Uint8Array> {
  const { signal, onProgress } = opts
  // A copy of its own: drawing the pictures alone switches the rest of each page off.
  const engine = await PdfEngine.create()
  try {
    onProgress?.('Opening PDF…')
    const opened = await engine.call('open', [opts.pdfBytes.slice().buffer, opts.password ?? '', opts.layers ?? {}], { signal })
    const pages = opened.pages
    if (!pages.length) throw new Error('This PDF has no pages to convert.')
    const stats = await engine.call('documentTextStats', [true], { signal })
    const scans = pages.map((_, i) => !!stats[i] && isScannedPage(stats[i])).map((scan, i) => (scan ? i : -1)).filter((i) => i >= 0)

    // Every page a scan: the recognizer's own reconstruction reads them best.
    if (scans.length === pages.length && opts.recognize) {
      const results = await opts.recognize(engine, pages, scans)
      signal?.throwIfAborted()
      onProgress?.('Building Word document…')
      const { ocrResultsToDocx } = await import('./ocr/toDocx')
      return await ocrResultsToDocx(results, opts.title, { width: pages[0].width, height: pages[0].height }, signal)
    }

    // Keep one layout throughout the document. Scanned pages need OCR.
    const positioned = !scans.length && !stats.some((stat) => stat.ocrLayer) && stats.some((stat) => stat.fixedLayout)
    const out: PageOut[] = []
    const media: Uint8Array[] = []
    let offset = 0
    for (let i = 0; i < pages.length; i++) {
      signal?.throwIfAborted()
      onProgress?.(pages.length > 1 ? `Reading page ${i + 1} of ${pages.length}…` : 'Reading the page…')
      const layout = await engine.call('layout', [pages[i].key, true, positioned], { signal, priority: Priority.action })
      const pictures: PictureOut[] = []
      for (const picture of layout.pictures) {
        const encoded = await encodePicture(picture)
        if (!encoded) continue
        pictures.push({ ...picture.box, offset, length: encoded.bytes.length, contentType: encoded.type, figure: picture.figure })
        media.push(encoded.bytes)
        offset += encoded.bytes.length
      }
      // A scan's text layer (an OCR'd PDF) is text read off the scan.
      const fragments = layout.fragments.map(({ invisible, ...f }) => (invisible ? { ...f, ocr: true } : f))
      out.push({ width: layout.width, height: layout.height, fragments, rules: layout.rules, boxes: layout.boxes, pictures })
    }

    if (scans.length && opts.recognize) {
      const results = await opts.recognize(engine, pages, scans)
      for (const result of results) {
        const page = out[result.pageIndex]
        if (!page) continue
        // The page's own text stays; recognized words fill in where it has none.
        const own = page.fragments
        const free = (f: FragmentOut) => !own.some((o) => f.x + f.w / 2 >= o.x && f.x + f.w / 2 <= o.x + o.w && f.y + f.h / 2 >= o.y && f.y + f.h / 2 <= o.y + o.h)
        page.fragments = [...own, ...ocrFragments(result, page.width, page.height).filter(free)]
      }
    }
    signal?.throwIfAborted()

    onProgress?.('Building Word document…')
    if (positioned) await fitLines(out)
    else await calibrateFontWidths(out)
    const blob = new Uint8Array(offset)
    let at = 0
    for (const bytes of media) {
      blob.set(bytes, at)
      at += bytes.length
    }
    // The worker takes `blob`, which nothing here uses again.
    return await pdfToDocxOffThread(JSON.stringify({ title: opts.title, pages: out, positioned }), blob, signal)
  } finally {
    engine.destroy()
  }
}

/** CSS font stack matching `crates/office-engine/src/style.rs` so width checks see the same fallback. */
function cssFamily(name?: string): string {
  const clean = (name ?? '').trim().replace(/"/g, '')
  const lower = clean.toLowerCase()
  if (lower === 'calibri' || lower === 'calibri light') return `"${clean}", "Carlito", sans-serif`
  if (lower === 'cambria' || lower === 'cambria math') return `"${clean}", "Caladea", serif`
  if (lower === 'arial' || lower === 'helvetica' || lower === 'helvetica neue' || lower === 'arial nova') return `"${clean}", "Liberation Sans", sans-serif`
  if (lower === 'arial narrow' || lower === 'liberation sans narrow') return `"${clean}", "Writan Sans Narrow", sans-serif`
  if (lower === 'times new roman' || lower === 'times') return `"${clean}", "Liberation Serif", serif`
  if (lower === 'courier new' || lower === 'courier') return `"${clean}", "Liberation Mono", monospace`
  if (/mono|courier|consolas|menlo|code|typewriter|lucida console/.test(lower)) {
    return clean ? `"${clean}", "Liberation Mono", monospace` : '"Liberation Mono", monospace'
  }
  if (!lower.includes('sans') && /serif|times|georgia|garamond|cambria|book|palatino|baskerville|minion|caladea/.test(lower)) {
    return clean ? `"${clean}", "Liberation Serif", serif` : '"Liberation Serif", serif'
  }
  return clean ? `"${clean}", "Carlito", "Liberation Sans", sans-serif` : '"Carlito", "Liberation Sans", sans-serif'
}

/** The CSS font of a span's letters, `px` in size. */
function cssFont({ font, bold, italic }: { font?: string; bold: boolean; italic: boolean }, px: number): string {
  return `${italic ? 'italic ' : ''}${bold ? 'bold ' : ''}${px}px ${cssFamily(font)}`
}

/** Leave the space occupied by the next formula clear even with a substitute font. */
async function fitLines(pages: PageOut[]) {
  const spans = pages.flatMap((page) => page.fragments).flatMap((frag) => frag.spans)
  // Name the substitute we measure. Otherwise another reader can choose
  // a wider font, run past a tab stop and shift the rest of the page.
  for (const span of spans) if (!span.font || missingFont(span.font)) span.font = replacementFont(span.font ?? '')
  await loadFonts(new Set(spans.map((span) => cssFont(span, 100))))
  for (const page of pages) {
    for (const frag of page.fragments) {
      // Measure in the same units as the Word editor. Rounding a whole line down to
      // the next half point can leave a conspicuous hole before an inline equation.
      let width = 0
      let spaces = 0
      for (const span of frag.spans) {
        const font = cssFont(span, 100)
        span.size = Math.max(1, Math.round(span.size * 2) / 2)
        width += host.width(font, span.text) * span.size / 100
        spaces += (span.text.split(' ').length - 1) * host.width(font, ' ') * span.size / 100
      }
      if (!width || !frag.w) continue
      const scale = frag.w / width
      const spaceScale = spaces ? 1 + (frag.w - width) / spaces : 0
      if (Math.abs(width - frag.w) < 0.6) continue
      if (spaceScale >= 0.55 && spaceScale <= 1.45 && frag.spans.every((s) => !s.link)) {
        // PDF justification varies the spaces. Keep the letters at the same size
        // on adjacent lines, and make each adjusted space an ordinary Word run.
        frag.spans = frag.spans.flatMap((span) =>
          span.text.split(/( +)/).filter(Boolean).map((text) => ({
            ...span, text, size: text.startsWith(' ') ? Math.round(span.size * spaceScale * 2) / 2 : span.size,
          })),
        )
      } else {
        for (const span of frag.spans) span.size = Math.max(1, Math.floor(span.size * Math.min(1.15, scale) * 2) / 2)
      }
    }
  }
}

/**
 * When the PDF uses a font this computer lacks (or a condensed font) and the local fallback renders
 * noticeably wider than the PDF's glyph boxes, scales those spans down so wrapped lines and page
 * breaks stay close to the PDF instead of spilling onto extra pages.
 */
async function calibrateFontWidths(pages: PageOut[]) {
  const canvas = typeof OffscreenCanvas === 'function' ? new OffscreenCanvas(1, 1) : typeof document !== 'undefined' ? document.createElement('canvas') : null
  const ctx = canvas?.getContext('2d') as CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D | null
  if (!ctx) return

  type Sample = { text: string; size: number; w: number }
  const samples = new Map<string, { font?: string; bold: boolean; italic: boolean; list: Sample[] }>()
  for (const page of pages) {
    for (const frag of page.fragments) {
      if (frag.ocr || frag.angle) continue
      for (const span of frag.spans) {
        const text = span.text.trim()
        if (text.length < 8 || !(span.w > 10) || !(span.size >= 5)) continue
        const key = `${span.font ?? ''}|${span.bold ? 1 : 0}|${span.italic ? 1 : 0}`
        let entry = samples.get(key)
        if (!entry) {
          entry = { font: span.font, bold: span.bold, italic: span.italic, list: [] }
          samples.set(key, entry)
        }
        if (entry.list.length < 24) entry.list.push({ text, size: span.size, w: span.w })
      }
    }
  }
  // Writan's own fonts load on first use. These are the ones WordEngine will draw with.
  await loadFonts([...samples.values()].map((sample) => cssFont(sample, 100)))

  const scales = new Map<string, number>()
  for (const [key, sample] of samples) {
    const { font, list } = sample
    if (list.length < 3) continue
    const isMissing = !font || missingFont(font)
    const ratios: number[] = []
    for (const s of list) {
      ctx.font = cssFont(sample, (s.size * 96) / 72)
      const localPt = (ctx.measureText(s.text).width * 72) / 96
      if (localPt > 0 && s.w > 0) ratios.push(localPt / s.w)
    }
    if (ratios.length < 3) continue
    ratios.sort((a, b) => a - b)
    const median = ratios[Math.floor(ratios.length / 2)]
    // Missing fonts adjust once 2% wider (with 2% headroom for half-point rounding); installed
    // fonts adjust only when the PDF condensed them (>12%).
    const threshold = isMissing ? 1.02 : 1.12
    if (median > threshold) {
      scales.set(key, Math.max(0.72, (isMissing ? 0.98 : 1) / median))
    }
  }
  if (!scales.size) return

  for (const page of pages) {
    for (const frag of page.fragments) {
      if (frag.ocr || frag.angle) continue
      let maxScaled = 0
      let allScaled = frag.spans.length > 0
      for (const span of frag.spans) {
        const key = `${span.font ?? ''}|${span.bold ? 1 : 0}|${span.italic ? 1 : 0}`
        const scale = scales.get(key)
        if (scale !== undefined) {
          // Floor to half-points so Word's half-point size never rounds back above the PDF's width.
          span.size = Math.max(4, Math.floor(span.size * scale * 2) / 2)
          maxScaled = Math.max(maxScaled, span.size)
        } else {
          allScaled = false
        }
      }
      if (allScaled && maxScaled > 0) {
        frag.size = maxScaled
      }
    }
  }
}

/** Recognized words as layout fragments, one per word, in points. */
function ocrFragments(result: OcrPageResult, widthPt: number, heightPt: number): FragmentOut[] {
  const sx = result.widthPx > 0 ? widthPt / result.widthPx : 0.75
  const sy = result.heightPx > 0 ? heightPt / result.heightPx : 0.75
  const fragments: FragmentOut[] = []
  if (result.detectedRotation !== 0) {
    // Words on a turned scan are boxed on the picture as it lies; stack its lines instead.
    let y = 72
    for (const paragraph of result.blocks.flatMap((b) => b.paragraphs)) {
      for (const line of paragraph.lines) {
        const text = line.text.trim()
        if (!text) continue
        y += 14
        fragments.push({ x: 72, y: y - 9, w: widthPt - 144, h: 12, baseline: y, size: 11, rtl: line.rtl, ocr: true, spans: [{ text, x: 72, w: widthPt - 144, baseline: y, size: 11, bold: false, italic: false }] })
      }
      y += 10
    }
    return fragments
  }
  for (const line of result.blocks.flatMap((b) => b.paragraphs).flatMap((p) => p.lines)) {
    const lineHeight = line.bbox.h * sy
    for (const word of line.words) {
      const text = word.text.trim()
      if (!text) continue
      const x = word.bbox.x * sx
      const y = word.bbox.y * sy
      const w = word.bbox.w * sx
      const h = word.bbox.h * sy
      const baseline = (word.baseline ?? line.baseline ?? word.bbox.y + word.bbox.h) * sy
      const size = Math.max(4, Math.min(72, word.fontSizePx > 0 ? word.fontSizePx * sy : lineHeight / 1.2))
      fragments.push({ x, y, w, h, baseline, size, rtl: word.rtl, ocr: true, spans: [{ text, x, w, baseline, size, bold: false, italic: false }] })
    }
  }
  return fragments
}

/** A picture as JPEG (an opaque photo) or PNG (drawings and anything see-through), or nothing when it's blank. */
async function encodePicture(picture: LayoutPicture): Promise<{ bytes: Uint8Array; type: string } | null> {
  const { width, height } = picture
  const data = new Uint8ClampedArray(picture.data)
  let opaque = true
  let blank = true
  for (let i = 3; i < data.length; i += 4) {
    if (data[i] < 255) opaque = false
    if (data[i] > 0) blank = false
    if (!opaque && !blank) break
  }
  if (blank) return null
  const type = opaque && !picture.figure && width * height > 40_000 ? 'image/jpeg' : 'image/png'
  const image = new ImageData(data, width, height)
  let blob: Blob | null
  if (typeof OffscreenCanvas === 'function') {
    const canvas = new OffscreenCanvas(width, height)
    canvas.getContext('2d')!.putImageData(image, 0, 0)
    blob = await canvas.convertToBlob({ type, quality: 0.9 })
  } else {
    const canvas = document.createElement('canvas')
    canvas.width = width
    canvas.height = height
    canvas.getContext('2d')!.putImageData(image, 0, 0)
    blob = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, type, 0.9))
  }
  if (!blob) throw new Error('Couldn’t encode a PDF picture.')
  return { bytes: new Uint8Array(await blob.arrayBuffer()), type: blob.type || type }
}
