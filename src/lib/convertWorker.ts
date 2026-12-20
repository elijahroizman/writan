/// <reference lib="webworker" />

import initWasm, { convertDocument, notesToDocx, ocrToDocx, pdfToDocx, toMarkdown } from '../engine/wasm/office_convert_wasm'
import { isLegacyPpt, legacyPptToPptx } from '../engine/ppt/load'
import wasmUrl from '../engine/wasm/office_convert_wasm_bg.wasm?url'

export type ConvertWorkerRequest =
  | { id: number; kind: 'toMarkdown'; bytes: Uint8Array; name: string }
  | { id: number; kind: 'convertDocument'; bytes: Uint8Array; name: string; target: string }
  /** A Markdown or text note as Word. `json`: the pictures it shows, their bytes in `media` at the offsets it gives. */
  | { id: number; kind: 'notesToDocx'; bytes: Uint8Array; name: string; json: string; media: Uint8Array }
  /** `json`: the OCR results (`OcrDocumentInput` in ocr/toDocx.ts). */
  | { id: number; kind: 'ocrToDocx'; json: string }
  /** `json`: the PDF's page layout; `media`: its pictures' bytes, at the offsets the layout gives. */
  | { id: number; kind: 'pdfToDocx'; json: string; media: Uint8Array }

export type ConvertWorkerResponse =
  | { id: number; kind: 'text'; text: string }
  | { id: number; kind: 'bytes'; bytes: Uint8Array }
  | { id: number; kind: 'error'; message: string }

let ready: Promise<unknown> | null = null

function ensureReady(): Promise<unknown> {
  ready ??= initWasm({ module_or_path: wasmUrl }).catch((err) => {
    ready = null
    throw err
  })
  return ready
}

function replyBytes(id: number, bytes: Uint8Array) {
  const reply: ConvertWorkerResponse = { id, kind: 'bytes', bytes }
  self.postMessage(reply, [bytes.buffer])
}

self.onmessage = async (event: MessageEvent<ConvertWorkerRequest>) => {
  const msg = event.data
  try {
    await ensureReady()
    if (msg.kind === 'ocrToDocx') return replyBytes(msg.id, ocrToDocx(msg.json))
    if (msg.kind === 'pdfToDocx') return replyBytes(msg.id, pdfToDocx(msg.json, msg.media))
    if (msg.kind === 'notesToDocx') return replyBytes(msg.id, notesToDocx(msg.bytes, msg.name, msg.json, msg.media))
    let bytes = msg.bytes
    let name = msg.name
    if (isLegacyPpt(bytes)) {
      bytes = await legacyPptToPptx(bytes)
      name = name.replace(/\.ppt$/i, '.pptx')
    }
    if (msg.kind === 'toMarkdown') {
      const reply: ConvertWorkerResponse = { id: msg.id, kind: 'text', text: toMarkdown(bytes, name) }
      self.postMessage(reply)
      return
    }
    replyBytes(msg.id, convertDocument(bytes, name, msg.target))
  } catch (err) {
    const reply: ConvertWorkerResponse = { id: msg.id, kind: 'error', message: err instanceof Error ? err.message : String(err) }
    self.postMessage(reply)
  }
}
