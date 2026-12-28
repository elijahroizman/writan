/// <reference lib="webworker" />

import type { TableHint } from './protocol'
import { tableHints, type HintedPage } from './tableHints'

export interface TableHintsRequest {
  id: number
  page: HintedPage
}

export interface TableHintsResponse {
  id: number
  /** Left out if they couldn't be worked out. */
  hints?: TableHint[]
}

self.onmessage = ({ data: { id, page } }: MessageEvent<TableHintsRequest>) => {
  let hints: TableHint[] | undefined
  try {
    hints = tableHints(page)
  } catch {
    // The Word writer finds tables by itself then.
  }
  self.postMessage({ id, hints } satisfies TableHintsResponse)
}
