import { createWorkerRpc } from '../../../lib/workerRpc'
import type { PageLayout, TableHint } from './protocol'
import type { HintedPage } from './tableHints'
import type { TableHintsRequest, TableHintsResponse } from './tableHintsWorker'

/**
 * Whether a page can have a table: it has lines, or rows of text with something short beside
 * something else. Two columns of prose have neither, and loading Tablextract for them takes memory.
 */
export function mayHaveTable({ width, fragments, rules }: HintedPage): boolean {
  if (rules.length > 2) return true
  const upright = fragments.filter((f) => !f.angle && !f.rtl && !f.invisible).sort((a, b) => a.baseline - b.baseline)
  let rows = 0
  for (let i = 0, end = 0; i < upright.length; i = end) {
    for (end = i + 1; end < upright.length && upright[end].baseline - upright[end - 1].baseline <= Math.max(1, upright[end].size * 0.3); ) end++
    if (end - i > 1 && upright.slice(i, end).some((f) => f.w < width * 0.2) && ++rows > 1) return true
  }
  return false
}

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
      if (!mayHaveTable({ width, height, fragments, rules })) return undefined
      try {
        return (await rpc.call({ page: { width, height, fragments, rules } }, [], signal)).hints
      } catch {
        return undefined
      }
    },
    end: () => rpc.dispose(),
  }
}
