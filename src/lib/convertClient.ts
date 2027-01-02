import type { ConvertWorkerRequest, ConvertWorkerResponse } from './convertWorker'
import type { NotePicture } from './markdownPictures'
import { createWorkerRpc, toTransferCopy, toTransferOwned } from './workerRpc'

const rpc = createWorkerRpc<ConvertWorkerRequest, ConvertWorkerResponse>({
  create: () => new Worker(new URL('./convertWorker.ts', import.meta.url), { type: 'module', name: 'writan-office-convert' }),
  errorMessage: 'The Office conversion worker stopped unexpectedly.',
  unreadableMessage: 'The Office conversion worker returned unreadable data.',
  getError: (res) => (res.kind === 'error' ? res.message : undefined),
})

async function bytesReply(res: Promise<ConvertWorkerResponse>): Promise<Uint8Array> {
  const reply = await res
  if (reply.kind !== 'bytes') throw new Error('The Office conversion worker gave an unexpected answer.')
  return reply.bytes
}

/** Office-format conversion in a worker, so a large document does not freeze the editor shell. */
export async function convertDocumentOffThread(bytes: Uint8Array, name: string, target: string, signal?: AbortSignal): Promise<Uint8Array> {
  const copy = toTransferCopy(bytes)
  const res = await rpc.call({ kind: 'convertDocument', bytes: copy, name, target }, [copy.buffer], signal)
  if (res.kind !== 'bytes') throw new Error('The Office conversion worker gave an unexpected answer.')
  return res.bytes
}

/** A Markdown or text note (`name` says which) as a Word document, with the pictures it shows, in a worker. */
export function notesToDocxOffThread(bytes: Uint8Array, name: string, pictures: NotePicture[], signal?: AbortSignal): Promise<Uint8Array> {
  const media = new Uint8Array(pictures.reduce((n, p) => n + p.bytes.length, 0))
  let offset = 0
  const list = pictures.map(({ src, type, width, height, bytes: b }) => {
    media.set(b, offset)
    offset += b.length
    return { src, type, width, height, offset: offset - b.length, length: b.length }
  })
  const copy = toTransferCopy(bytes)
  return bytesReply(rpc.call({ kind: 'notesToDocx', bytes: copy, name, json: JSON.stringify(list), media }, [copy.buffer, media.buffer], signal))
}

/** Office-to-Markdown extraction in a worker, so a large document does not freeze the editor shell. */
export async function markdownOffThread(bytes: Uint8Array, name: string, signal?: AbortSignal): Promise<string> {
  const copy = toTransferCopy(bytes)
  const res = await rpc.call({ kind: 'toMarkdown', bytes: copy, name }, [copy.buffer], signal)
  if (res.kind !== 'text') throw new Error('The Office conversion worker gave an unexpected answer.')
  return res.text
}

/** The phrase in a document that names it, from its text as Markdown, or null when none clearly does. `model` is `nameModel.bin`, handed over to the worker. */
export async function nameOffThread(text: string, model: Uint8Array): Promise<string | null> {
  const owned = toTransferOwned(model)
  const res = await rpc.call({ kind: 'nameDocument', text, model: owned }, [owned.buffer])
  if (res.kind !== 'name') throw new Error('The Office conversion worker gave an unexpected answer.')
  return res.name
}

/** An editable Word document rebuilt from OCR results (`json`, as `ocrToDocx` takes them) in a worker. */
export function ocrToDocxOffThread(json: string, signal?: AbortSignal): Promise<Uint8Array> {
  return bytesReply(rpc.call({ kind: 'ocrToDocx', json }, [], signal))
}

/** Starts the worker ahead of a conversion that's sure to come. */
export const warmConvertWorker = () => rpc.start()

/**
 * An editable Word document rebuilt from a PDF's page layout (`json`) and its pictures' bytes
 * (`media`) in a worker. `media` is handed over to the worker when it owns its whole buffer, so
 * it's empty afterwards: pass a copy to keep using it. So are `models`, the networks that find tables and read formulas.
 */
export function pdfToDocxOffThread(json: string, media: Uint8Array, models: { tables?: Uint8Array; math?: Uint8Array } = {}, signal?: AbortSignal): Promise<Uint8Array> {
  const owned = toTransferOwned(media)
  const model = models.tables && toTransferOwned(models.tables)
  const math = models.math && toTransferOwned(models.math)
  const buffers = [owned, model, math].flatMap((b) => (b ? [b.buffer] : []))
  return bytesReply(rpc.call({ kind: 'pdfToDocx', json, media: owned, model, math }, buffers, signal))
}
