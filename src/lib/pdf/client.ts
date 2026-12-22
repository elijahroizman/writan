import { createWorkerRpc, toTransferCopy, toTransferOwned } from '../workerRpc'
import type { PdfWorkerRequest, PdfWorkerResponse } from './worker'

export interface PdfInspection {
  pageCount: number
  encrypted: boolean
  hasDigitalSignature: boolean
  signatureFields: string[]
  hasForms: boolean
  hasOutlines: boolean
  annotationCount: number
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

  async inspectPdf(pdfBytes: Uint8Array, signal?: AbortSignal): Promise<PdfInspection> {
    const copy = toTransferCopy(pdfBytes)
    const res = await this.rpc.call({ kind: 'inspectPdf', pdfBytes: copy }, [copy.buffer], signal)
    if (res.kind !== 'json') throw new Error('Unexpected response from PDF worker.')
    return JSON.parse(res.json) as PdfInspection
  }

  async injectOcrTextLayer(
    pdfBytes: Uint8Array,
    layersJson: string,
    fontPack: Uint8Array,
    opts: { signal?: AbortSignal; allowSigned?: boolean } = {},
  ): Promise<Uint8Array> {
    const copy = toTransferCopy(pdfBytes)
    const f = toTransferOwned(fontPack)
    const res = await this.rpc.call(
      { kind: 'injectOcrTextLayer', pdfBytes: copy, layersJson, fontPack: f, allowSigned: opts.allowSigned },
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
