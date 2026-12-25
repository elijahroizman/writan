/// <reference lib="webworker" />

import initWasm, {
  glyphFont,
  imagesToPdf,
  injectOcrTextLayer,
  inspectPdf,
  renderDocumentToPdf,
  renderSheetPages,
  textOutlines,
  textBoxToPdf,
} from './wasm/office_pdf_wasm.js'

export type PdfWorkerRequest =
  | { id: number; kind: 'renderDocument'; docJson: string; mediaPack: Uint8Array; fontPack: Uint8Array }
  | { id: number; kind: 'renderSheetPages'; docJson: string; pages: Uint8Array[]; fontPack: Uint8Array }
  | { id: number; kind: 'imagesToPdf'; pagesJson: string; mediaPack: Uint8Array; fontPack: Uint8Array }
  | { id: number; kind: 'textOutlines'; requests: string; fontPack: Uint8Array }
  | { id: number; kind: 'textBox'; boxJson: string; fontPack: Uint8Array }
  | { id: number; kind: 'glyphFont'; inputJson: string; fontPack: Uint8Array }
  | { id: number; kind: 'inspectPdf'; pdfBytes: Uint8Array; password: string }
  | { id: number; kind: 'injectOcrTextLayer'; pdfBytes: Uint8Array; layersJson: string; fontPack: Uint8Array; allowSigned: boolean; password: string }

export type PdfWorkerResponse =
  | { id: number; kind: 'bytes'; bytes: Uint8Array }
  | { id: number; kind: 'json'; json: string }
  | { id: number; kind: 'textBox'; pdf: Uint8Array; missing: string }
  | { id: number; kind: 'glyphFont'; font: Uint8Array; missing: string }
  | { id: number; kind: 'error'; message: string }

let ready: Promise<unknown> | null = null

function ensureReady(): Promise<unknown> {
  ready ??= initWasm()
  return ready
}

// Loading starts with the worker. A failure is the first request's to report.
ensureReady().catch(() => {})

self.onmessage = async (event: MessageEvent<PdfWorkerRequest>) => {
  const msg = event.data
  try {
    await ensureReady()
    switch (msg.kind) {
      case 'renderDocument': {
        const bytes = renderDocumentToPdf(msg.docJson, msg.mediaPack, msg.fontPack)
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'bytes', bytes }
        self.postMessage(reply, [bytes.buffer])
        return
      }
      case 'renderSheetPages': {
        const bytes = renderSheetPages(msg.docJson, msg.pages, msg.fontPack)
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'bytes', bytes }
        self.postMessage(reply, [bytes.buffer])
        return
      }
      case 'imagesToPdf': {
        const bytes = imagesToPdf(msg.pagesJson, msg.mediaPack, msg.fontPack)
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'bytes', bytes }
        self.postMessage(reply, [bytes.buffer])
        return
      }
      case 'textOutlines': {
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'json', json: textOutlines(msg.requests, msg.fontPack) }
        self.postMessage(reply)
          return
        }
      case 'textBox': {
        const [pdf, missing] = textBoxToPdf(msg.boxJson, msg.fontPack) as [Uint8Array, string]
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'textBox', pdf, missing }
        self.postMessage(reply, [pdf.buffer])
        return
      }
      case 'glyphFont': {
        const [font, missing] = glyphFont(msg.inputJson, msg.fontPack) as [Uint8Array, string]
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'glyphFont', font, missing }
        self.postMessage(reply, [font.buffer])
        return
      }
      case 'inspectPdf': {
        const json = inspectPdf(msg.pdfBytes, msg.password)
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'json', json }
        self.postMessage(reply)
        return
      }
      case 'injectOcrTextLayer': {
        const bytes = injectOcrTextLayer(msg.pdfBytes, msg.layersJson, msg.fontPack, msg.allowSigned, msg.password)
        const reply: PdfWorkerResponse = { id: msg.id, kind: 'bytes', bytes }
        self.postMessage(reply, [bytes.buffer])
        return
      }
    }
  } catch (err) {
    const message = err instanceof Error ? err.message : String(err)
    const reply: PdfWorkerResponse = { id: msg.id, kind: 'error', message }
    self.postMessage(reply)
  }
}
