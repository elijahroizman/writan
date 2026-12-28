import { createWorkerRpc } from '../../../lib/workerRpc'
import type { PageLayout, TableHint } from './protocol'
import type { TableHintsRequest, TableHintsResponse } from './tableHintsWorker'

/**
 * Works out a PDF's table hints in a worker of its own, while the PDF worker reads the next page.
 * `end` once they're all there: Tablextract keeps a lot of memory.
 */
export function tableHinter(signal?: AbortSignal) {
  const rpc = createWorkerRpc<TableHintsRequest, TableHintsResponse>({
    create: () => new Worker(new URL('./tableHintsWorker.ts', import.meta.url), { type: 'module', name: 'writan-table-hints' }),
    errorMessage: 'The table worker stopped unexpectedly.',
    getError: () => undefined,
  })
  return {
    /** Only for ordinary pages of text. On others, and if this fails, the Word writer finds tables by itself. */
    async find({ width, height, fragments, rules }: PageLayout): Promise<TableHint[] | undefined> {
      if (fragments.length < 6 || fragments.length > 5000 || rules.length > 5000) return undefined
      try {
        return (await rpc.call({ page: { width, height, fragments, rules } }, [], signal)).hints
      } catch {
        return undefined
      }
    },
    end: () => rpc.dispose(),
  }
}
