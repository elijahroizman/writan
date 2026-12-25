import { createWorkerRpc, toTransferCopy, toTransferOwned } from '../workerRpc'
import type { PdfWorkerRequest, PdfWorkerResponse } from './worker'

export interface PdfInspection {
  pageCount: number
  encrypted: boolean
  hasDigitalSignature: boolean
  signatureFields: string[]
  hasForms: boolean
  annotationCount: number
}

export interface GlyphFontInput {
  /** A CSS font, whose families are tried first, in order: `1px "Noto Sans JP", "Arial"`. */
  font: string
  /** Glyph n + 1 shows `glyphs[n]`. */
  glyphs: {
    /** One letter, or the few a ligature stands for. */
    text: string
    /** The character PDFium asks for it by, or with `symbol` a simple font's code. */
    code?: number
    /** Joined to the letter before it, or after it, in reading order (Arabic). */
    before?: boolean
    after?: boolean
    /** Stretch it to this width, in thousandths of the size. */
    width?: number
  }[]
  symbol?: boolean
}

export class PdfEngineClient {
  private rpc = createWorkerRpc<PdfWorkerRequest, PdfWorkerResponse>({
    create: () => new Worker(new URL('./worker.ts', import.meta.url), { type: 'module', name: 'writan-pdf-export' }),
    errorMessage: 'The PDF export worker stopped unexpectedly.',
    unreadableMessage: 'The PDF export worker returned unreadable data.',
    getError: (res) => (res.kind === 'error' ? res.message : undefined),
  })

  async renderDocument(docJson: string, mediaPack: Uint8Array, fontPack: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
    const m = toTransferOwned(mediaPack)
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call({ kind: 'renderDocument', docJson, mediaPack: m, fontPack: f }, [m.buffer, f.buffer], signal)
    if (res.kind !== 'bytes') throw new Error('Unexpected response from PDF worker.')
    return res.bytes
  }

  async renderSheetPages(docJson: string, pages: Uint8Array[], fontPack: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
    const owned = pages.map(toTransferOwned)
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call({ kind: 'renderSheetPages', docJson, pages: owned, fontPack: f }, [...owned.map((p) => p.buffer), f.buffer], signal)
    if (res.kind !== 'bytes') throw new Error('Unexpected response from PDF worker.')
    return res.bytes
  }

  async imagesToPdf(pagesJson: string, mediaPack: Uint8Array, fontPack: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
    const m = toTransferOwned(mediaPack)
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call({ kind: 'imagesToPdf', pagesJson, mediaPack: m, fontPack: f }, [m.buffer, f.buffer], signal)
    if (res.kind !== 'bytes') throw new Error('Unexpected response from PDF worker.')
    return res.bytes
  }

  /** The outlines of texts, `[{ font, text, rtl }]` as JSON, as `[{ width, d } | null]`, for WordArt. */
  async textOutlines(requests: string, fontPack: Uint8Array): Promise<string> {
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call({ kind: 'textOutlines', requests, fontPack: f }, [f.buffer])
    if (res.kind !== 'json') throw new Error('Unexpected response from PDF worker.')
    return res.json
  }

  /** A form field's or text box's text (office-pdf's `TextBoxInput`), and the letters no font in the pack has. */
  async textBox(boxJson: string, fontPack: Uint8Array): Promise<{ pdf: Uint8Array; missing: string }> {
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call({ kind: 'textBox', boxJson, fontPack: f }, [f.buffer])
    if (res.kind !== 'textBox') throw new Error('Unexpected response from PDF worker.')
    return res
  }

  /**
   * One TrueType font of chosen letters from the pack's fonts, for PDFium, and the letters no font in
   * the pack has (office-pdf's `glyph_font`).
   */
  async glyphFont(input: GlyphFontInput, fontPack: Uint8Array): Promise<{ font: Uint8Array; missing: string }> {
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call({ kind: 'glyphFont', inputJson: JSON.stringify(input), fontPack: f }, [f.buffer])
    if (res.kind !== 'glyphFont') throw new Error('Unexpected response from PDF worker.')
    return res
  }

  /** `password` is the one an encrypted PDF was opened with. */
  async inspectPdf(pdfBytes: Uint8Array, signal?: AbortSignal, password = ''): Promise<PdfInspection> {
    const copy = toTransferCopy(pdfBytes)
    const res = await this.rpc.call({ kind: 'inspectPdf', pdfBytes: copy, password }, [copy.buffer], signal)
    if (res.kind !== 'json') throw new Error('Unexpected response from PDF worker.')
    return JSON.parse(res.json) as PdfInspection
  }

  async injectOcrTextLayer(
    pdfBytes: Uint8Array,
    layersJson: string,
    fontPack: Uint8Array,
    opts: { signal?: AbortSignal; allowSigned?: boolean; password?: string } = {},
  ): Promise<Uint8Array> {
    const copy = toTransferCopy(pdfBytes)
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call(
      { kind: 'injectOcrTextLayer', pdfBytes: copy, layersJson, fontPack: f, allowSigned: !!opts.allowSigned, password: opts.password ?? '' },
      [copy.buffer, f.buffer],
      opts.signal,
    )
    if (res.kind !== 'bytes') throw new Error('Unexpected response from PDF worker.')
    return res.bytes
  }

  /** Gets the engine loading while an export still has work to do on the page. */
  start(): void {
    this.rpc.start()
  }

  dispose(): void {
    this.rpc.dispose(new DOMException('PDF engine client disposed', 'AbortError'))
  }
}

export const pdfEngineClient = new PdfEngineClient()
