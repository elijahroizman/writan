import type { ConvertWorkerRequest, ConvertWorkerResponse } from './convertWorker'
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

/** Office-to-Markdown extraction in a worker, so a large document does not freeze the editor shell. */
export async function markdownOffThread(bytes: Uint8Array, name: string, signal?: AbortSignal): Promise<string> {
  const copy = toTransferCopy(bytes)
  const res = await rpc.call({ kind: 'toMarkdown', bytes: copy, name }, [copy.buffer], signal)
  if (res.kind !== 'text') throw new Error('The Office conversion worker gave an unexpected answer.')
  return res.text
}

/** An editable Word document rebuilt from OCR results (`json`, as `ocrToDocx` takes them) in a worker. */
export function ocrToDocxOffThread(json: string, signal?: AbortSignal): Promise<Uint8Array> {
  return bytesReply(rpc.call({ kind: 'ocrToDocx', json }, [], signal))
}

/**
 * An editable Word document rebuilt from a PDF's page layout (`json`) and its pictures' bytes
 * (`media`) in a worker. `media` is handed over to the worker when it owns its whole buffer, so
 * it's empty afterwards: pass a copy to keep using it.
 */
export function pdfToDocxOffThread(json: string, media: Uint8Array, signal?: AbortSignal): Promise<Uint8Array> {
  const owned = toTransferOwned(media)
  return bytesReply(rpc.call({ kind: 'pdfToDocx', json, media: owned }, [owned.buffer], signal))
}
