import type { ConvertWorkerRequest, ConvertWorkerResponse } from './convertWorker'
import { createWorkerRpc, toTransferCopy } from './workerRpc'

const rpc = createWorkerRpc<ConvertWorkerRequest, ConvertWorkerResponse>({
  create: () => new Worker(new URL('./convertWorker.ts', import.meta.url), { type: 'module', name: 'writan-office-convert' }),
  errorMessage: 'The Office conversion worker stopped unexpectedly.',
  unreadableMessage: 'The Office conversion worker returned unreadable data.',
  getError: (res) => (res.kind === 'error' ? res.message : undefined),
})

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
